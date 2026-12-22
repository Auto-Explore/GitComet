use super::*;
use crate::model::LoadKind;
use gitcomet_core::domain::*;
use gitcomet_core::services::{BlameLine, SequencerState};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::time::SystemTime;

fn summary_with_live_halves(
    mode: gitcomet_core::domain::SubmoduleDiffSummaryMode,
) -> SubmoduleDiffSummary {
    let change = |name: &str| {
        SubmoduleInnerChange::new(PathBuf::from(name), FileStatusKind::Modified)
            .with_line_counts(Some(1), Some(0))
    };
    SubmoduleDiffSummary {
        path: PathBuf::from("vendor/lib"),
        mode,
        status: None,
        checkout_available: true,
        commit_id: None,
        parent_commit_id: None,
        checked_out_head: None,
        ranges: vec![gitcomet_core::domain::SubmoduleDiffRange {
            kind: gitcomet_core::domain::SubmoduleDiffRangeKind::CommitHistory,
            from: Some(CommitId("aaaa".into())),
            to: Some(CommitId("bbbb".into())),
            unavailable_reason: None,
            changes: vec![change("range.rs")],
        }],
        live_staged: vec![change("staged.rs")],
        live_unstaged: vec![change("unstaged.rs")],
    }
}

/// The pane draws live rows only for a worktree summary, and prev/next walks
/// this list by index -- so it must describe exactly the rows on screen.
#[test]
fn only_a_worktree_summary_has_live_inline_entries() {
    use gitcomet_core::domain::SubmoduleDiffSummaryMode;

    let worktree = summary_with_live_halves(SubmoduleDiffSummaryMode::Worktree);
    let paths: Vec<_> = submodule_inline_diff_entries(&worktree)
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    assert_eq!(
        paths,
        vec![
            PathBuf::from("range.rs"),
            PathBuf::from("staged.rs"),
            PathBuf::from("unstaged.rs")
        ]
    );

    let history = summary_with_live_halves(SubmoduleDiffSummaryMode::CommitHistory);
    let paths: Vec<_> = submodule_inline_diff_entries(&history)
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    assert_eq!(paths, vec![PathBuf::from("range.rs")]);
    assert!(
        submodule_inline_diff_target(&history, SubmoduleChangeSection::LiveStaged, 0).is_none(),
        "a commit-history summary has no live half to open"
    );
}

/// A row asks for the target alone; the list a click dispatches asks for the
/// whole entry. Both come from `submodule_change_at`, so they agree.
#[test]
fn a_rows_target_is_the_entry_the_click_selects() {
    use gitcomet_core::domain::SubmoduleDiffSummaryMode;

    let summary = summary_with_live_halves(SubmoduleDiffSummaryMode::Worktree);
    let entries = submodule_inline_diff_entries(&summary);
    for (index, section) in [
        SubmoduleChangeSection::Range(0),
        SubmoduleChangeSection::LiveStaged,
        SubmoduleChangeSection::LiveUnstaged,
    ]
    .into_iter()
    .enumerate()
    {
        let target = submodule_inline_diff_target(&summary, section, 0).expect("a target");
        assert_eq!(target, entries[index].target);
        assert_eq!(
            Some(&entries[index]),
            submodule_inline_diff_entry(&summary, section, 0).as_ref()
        );
    }
    assert!(
        submodule_inline_diff_target(&summary, SubmoduleChangeSection::Range(0), 1).is_none(),
        "past the end of a section there is no file"
    );
}

fn entry(name: &str) -> ViewHistoryEntry {
    ViewHistoryEntry {
        source: FileSource::Commit(CommitId(name.into())),
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
    }
}

#[test]
fn nav_stack_reconcile_seeds_origin_pushes_and_updates_in_place() {
    let history_view = MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit: None,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    let commit_view = MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit: Some(CommitId("aaa".into())),
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    let file_view = MainViewSnapshot {
        diff_target: Some(DiffTarget::commit(
            CommitId("aaa".into()),
            PathBuf::from("src/lib.rs"),
        )),
        edit_mode: false,
        content_preview: false,
        selected_commit: Some(CommitId("aaa".into())),
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };

    let mut h: NavStack<MainViewSnapshot> = NavStack::default();
    // Pre-change sync on the first navigation seeds the origin (history log).
    h.reconcile(history_view.clone(), false);
    // Selecting a commit then opening a file each push a distinct step.
    h.reconcile(commit_view.clone(), true);
    h.reconcile(file_view.clone(), true);
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![history_view.clone(), commit_view.clone(), file_view.clone()]
    );
    assert_eq!(h.cursor, 2);

    // Back steps one-by-one: file diff → commit details → history log.
    assert_eq!(h.step(ViewNavDir::Back), Some(commit_view.clone()));
    assert_eq!(h.step(ViewNavDir::Back), Some(history_view.clone()));
    assert!(!h.can_back());
    // Forward reopens them one-by-one.
    assert_eq!(h.step(ViewNavDir::Forward), Some(commit_view.clone()));
    assert_eq!(h.step(ViewNavDir::Forward), Some(file_view.clone()));

    // A non-push (background) change folds into the current entry without
    // adding a step or dropping forward history.
    let reloaded_file_view = MainViewSnapshot {
        content_preview: true,
        edit_mode: false,
        ..file_view.clone()
    };
    h.reconcile(reloaded_file_view.clone(), false);
    assert_eq!(h.len(), 3, "in-place update must not add a step");
    assert_eq!(*h.entries().nth(2).unwrap(), reloaded_file_view);
    assert_eq!(h.cursor, 2);
}

#[test]
fn a_retired_view_rewritten_in_place_comes_back_when_its_removal_is_undone() {
    use gitcomet_core::filesystem::{JournalMove, OperationId};
    let preview = MainViewSnapshot {
        diff_target: Some(DiffTarget::working_tree(
            PathBuf::from("a.rs"),
            DiffArea::Unstaged,
        )),
        content_preview: true,
        ..Default::default()
    };
    let undo = JournalMove::Undone(OperationId(7));
    let mut h: NavStack<MainViewSnapshot> = NavStack::default();
    h.reconcile_view(preview.clone(), true, false);
    h.update_live_entries(Some(undo), |_| false);
    let rewritten = MainViewSnapshot {
        unstaged_kind: Some(FileStatusKind::Deleted),
        ..preview.clone()
    };
    h.reconcile_view(rewritten.clone(), false, false);
    assert_eq!(h.current(), Some(&rewritten));
    assert!(h.current_is_retired());
    h.revive(undo, |view| {
        view.live_content_path() == preview.live_content_path()
    });
    assert!(!h.current_is_retired());
}

#[test]
fn view_history_records_and_navigates() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    assert!(!h.can_back());
    assert!(!h.can_forward());

    h.record(entry("a"));
    h.record(entry("b"));
    h.record(entry("c"));
    assert_eq!(h.cursor, 2);
    assert!(h.can_back());
    assert!(!h.can_forward());

    // Step back to b, then a.
    assert_eq!(h.step(ViewNavDir::Back), Some(entry("b")));
    assert_eq!(h.step(ViewNavDir::Back), Some(entry("a")));
    assert!(!h.can_back());
    // Clamped at the start.
    assert_eq!(h.step(ViewNavDir::Back), None);

    // Forward again to b.
    assert_eq!(h.step(ViewNavDir::Forward), Some(entry("b")));
    assert!(h.can_forward());
}

#[test]
fn view_history_new_open_truncates_forward() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    h.record(entry("c"));
    // Go back to a, then open a new view: forward (b, c) is dropped.
    h.step(ViewNavDir::Back);
    h.step(ViewNavDir::Back);
    h.record(entry("d"));
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![entry("a"), entry("d")],
        "forward history past the cursor is truncated on a new open"
    );
    assert_eq!(h.cursor, 1);
    assert!(!h.can_forward());
}

#[test]
fn seek_or_record_moves_cursor_to_existing_entry_without_mutating() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    h.record(entry("c"));
    // Realign onto an entry already present: only the cursor moves.
    h.seek_or_record(entry("a"));
    assert_eq!(h.cursor, 0);
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![entry("a"), entry("b"), entry("c")]
    );
    assert!(h.can_forward());
}

#[test]
fn seek_or_record_appends_when_entry_absent() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    // An entry not in the stack is recorded as a fresh destination.
    h.seek_or_record(entry("z"));
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![entry("a"), entry("b"), entry("z")]
    );
    assert_eq!(h.cursor, 2);
}

#[test]
fn view_history_dedupes_repeat_of_current() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("a"));
    assert_eq!(h.entries().cloned().collect::<Vec<_>>(), vec![entry("a")]);
    assert_eq!(h.cursor, 0);
}

#[test]
fn view_history_caps_length() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    for i in 0..(NAV_HISTORY_CAP + 5) {
        h.record(entry(&format!("c{i}")));
    }
    assert_eq!(h.len(), NAV_HISTORY_CAP);
    assert_eq!(h.cursor, NAV_HISTORY_CAP - 1);
    // Oldest entries were evicted; newest is current.
    assert_eq!(
        h.entries().next_back(),
        Some(&entry(&format!("c{}", NAV_HISTORY_CAP + 4)))
    );
}

#[test]
fn reconcile_leaves_history_intact_when_parked_mid_stack() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    h.record(entry("c"));
    // Navigate back to the middle entry "b".
    assert_eq!(h.step(ViewNavDir::Back), Some(entry("b")));
    assert_eq!(h.cursor, 1);

    // A background (non-push) change to a different snapshot must not rewrite
    // the historical entry nor drop the forward entry "c".
    h.reconcile(entry("x"), false);
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![entry("a"), entry("b"), entry("c")],
        "background change while parked mid-stack must not mutate saved history"
    );
    assert_eq!(h.cursor, 1);
    assert!(h.can_forward());
    assert_eq!(h.step(ViewNavDir::Forward), Some(entry("c")));
}

#[test]
fn reconcile_folds_background_change_into_live_tail() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    // At the live tail a background change still folds in place (no new step).
    h.reconcile(entry("b2"), false);
    assert_eq!(
        h.entries().cloned().collect::<Vec<_>>(),
        vec![entry("a"), entry("b2")]
    );
    assert_eq!(h.cursor, 1);
}

#[test]
fn clear_resets_stack() {
    let mut h: NavStack<ViewHistoryEntry> = NavStack::default();
    h.record(entry("a"));
    h.record(entry("b"));
    h.clear();
    assert!(h.is_empty());
    assert_eq!(h.cursor, 0);
    assert!(!h.can_back());
    assert!(!h.can_forward());
}

#[test]
fn reconcile_fold_collapses_consecutive_duplicate() {
    let history_log = MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit: None,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    let commit_view = MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit: Some(CommitId("aaa".into())),
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    let file_diff = MainViewSnapshot {
        diff_target: Some(DiffTarget::commit(
            CommitId("aaa".into()),
            PathBuf::from("src/lib.rs"),
        )),
        edit_mode: false,
        content_preview: false,
        selected_commit: Some(CommitId("aaa".into())),
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };

    let mut h: NavStack<MainViewSnapshot> = NavStack::default();
    h.reconcile(history_log.clone(), false);
    h.reconcile(commit_view.clone(), true);
    h.reconcile(file_diff.clone(), true);
    assert_eq!(h.cursor, 2);
    assert_eq!(h.len(), 3);

    // Folding the cleared-diff state in-place makes it match the
    // previous entry (commit details), so the stack collapses back
    // to that entry instead of creating a consecutive duplicate.
    h.reconcile(commit_view.clone(), false);
    assert_eq!(h.len(), 2, "duplicate entries collapsed into original");
    assert_eq!(h.cursor, 1);
    assert_eq!(*h.entries().nth(1).unwrap(), commit_view);
}

#[test]
fn reconcile_fold_no_collapse_when_not_adjacent_duplicate() {
    let view_a = MainViewSnapshot {
        diff_target: Some(DiffTarget::working_tree(
            PathBuf::from("a.txt"),
            DiffArea::Unstaged,
        )),
        edit_mode: false,
        content_preview: false,
        selected_commit: None,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    let view_b = MainViewSnapshot {
        diff_target: Some(DiffTarget::working_tree(
            PathBuf::from("b.txt"),
            DiffArea::Unstaged,
        )),
        edit_mode: false,
        content_preview: false,
        selected_commit: None,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };

    let mut h: NavStack<MainViewSnapshot> = NavStack::default();
    let empty = MainViewSnapshot {
        diff_target: None,
        content_preview: false,
        edit_mode: false,
        selected_commit: None,
        range_selection: None,
        worktree_selection: None,
        unstaged_kind: None,
    };
    h.reconcile(empty.clone(), false);
    h.reconcile(view_a.clone(), true);
    h.reconcile(view_b.clone(), true);
    assert_eq!(h.len(), 3);

    // Folding into an adjacent entry that is *different* does not
    // collapse — it overwrites in place.
    let changed = MainViewSnapshot {
        content_preview: true,
        edit_mode: false,
        ..view_b.clone()
    };
    h.reconcile(changed.clone(), false);
    assert_eq!(h.len(), 3, "no collapse when adjacent differs");
    assert_eq!(*h.entries().nth(2).unwrap(), changed);
    assert_eq!(h.cursor, 2);
}

#[test]
fn browsing_commit_reflects_file_browser_source() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    );
    assert_eq!(repo.browsing_commit(), None);

    repo.file_browser.source = FileSource::Commit(CommitId("abc123".into()));
    assert_eq!(repo.browsing_commit(), Some(&CommitId("abc123".into())));

    repo.file_browser.source = FileSource::WorkingDirectory;
    assert_eq!(repo.browsing_commit(), None);
}

#[test]
fn app_state_clone_shares_heavy_repo_fields_via_arc() {
    let mut state = AppState::test_default();
    state.repos.push(RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));

    let repo = &mut state.repos[0];
    repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![Commit {
            id: CommitId("c1".into()),
            parent_ids: gitcomet_core::domain::CommitParentIds::new(),
            summary: "s1".into(),
            author: "a".into(),
            time: SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    }));
    repo.history_state.file_history = Loadable::Ready(Arc::new(LogPage {
        commits: Vec::new(),
        next_cursor: None,
    }));
    repo.diff_state.blame = Loadable::Ready(Arc::new(vec![BlameLine {
        commit_id: "c1".into(),
        author: "a".into(),
        author_time_unix: None,
        summary: "s1".into(),
        body: None,
        line: "line".to_string(),
        prior_exists: true,
        source_path: None,
        prior_commit: None,
    }]));
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: CommitId("c1".into()),
        message: "m".to_string(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: "t".to_string(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: Vec::new(),
    }));
    repo.diff_state.diff = Loadable::Ready(Arc::new(Diff {
        target: DiffTarget::commit(CommitId("c1".into()), "a.txt".into()),
        lines: Vec::new(),
    }));

    let cloned = state.clone();

    let repo1 = &state.repos[0];
    let repo2 = &cloned.repos[0];

    let Loadable::Ready(status1) = &repo1.status else {
        panic!("expected status ready");
    };
    let Loadable::Ready(status2) = &repo2.status else {
        panic!("expected status ready");
    };
    assert!(Arc::ptr_eq(status1, status2));
    assert_eq!(Arc::strong_count(status1), 2);

    let Loadable::Ready(log1) = &repo1.history_state.log else {
        panic!("expected log ready");
    };
    let Loadable::Ready(log2) = &repo2.history_state.log else {
        panic!("expected log ready");
    };
    assert!(Arc::ptr_eq(log1, log2));
    assert_eq!(Arc::strong_count(log1), 2);

    let Loadable::Ready(diff1) = &repo1.diff_state.diff else {
        panic!("expected diff ready");
    };
    let Loadable::Ready(diff2) = &repo2.diff_state.diff else {
        panic!("expected diff ready");
    };
    assert!(Arc::ptr_eq(diff1, diff2));
    assert_eq!(Arc::strong_count(diff1), 2);
}

fn new_repo() -> RepoState {
    RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    )
}

fn file_status(path: &str, kind: FileStatusKind) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind,
        conflict: None,
        submodule: None,
    }
}

fn log_request(scope: LogScope, author: Option<&str>, cursor: Option<LogCursor>) -> PendingLogLoad {
    PendingLogLoad {
        focus: Default::default(),
        walk: scope.into(),
        author: author.map(str::to_owned),
        limit: 20,
        cursor,
    }
}

fn test_log_request() -> PendingLogLoad {
    log_request(LogScope::FullReachable, None, None)
}

#[test]
fn a_focus_change_supersedes_the_current_walk_and_pending_pagination() {
    let mut loads = RepoLoadsInFlight::default();
    let initial = test_log_request();
    let first = loads.request_log(initial.clone()).unwrap();
    let mut pagination = initial.clone();
    pagination.cursor = Some(test_cursor("next"));
    assert!(loads.request_log(pagination).is_none());
    let mut focused = initial;
    focused.focus = HistoryFocusSet::from_iter([HistoryFocus::local_branch("feature")]);
    let replacement = loads.request_log(focused).unwrap();
    assert_ne!(replacement, first);
    assert!(!loads.is_active_log_reply(first));
    assert!(loads.is_active_log_reply(replacement));
    assert!(loads.finish_log(first, |_| {}).is_none());
    assert!(loads.finish_log(replacement, |_| {}).is_none());
    assert!(!loads.log_in_flight());
}

fn test_cursor(id: &str) -> LogCursor {
    LogCursor {
        last_seen: CommitId(id.into()),
        resume_from: None,
        resume_token: None,
    }
}

#[test]
fn request_primary_refresh_batch_marks_all_primary_loads_when_idle() {
    let mut loads = RepoLoadsInFlight::default();

    assert!(
        loads
            .request_primary_refresh_batch(test_log_request())
            .is_some()
    );
    assert!(loads.is_in_flight(LoadKind::HeadBranch));
    assert!(loads.is_in_flight(LoadKind::UpstreamDivergence));
    assert!(loads.is_in_flight(LoadKind::RebaseState));
    assert!(loads.is_in_flight(LoadKind::MergeCommitMessage));
    assert!(loads.is_in_flight(LoadKind::WorktreeStatus));
    assert!(loads.is_in_flight(LoadKind::StagedStatus));
    assert!(loads.log_in_flight());
}

#[test]
fn request_primary_refresh_batch_skips_when_any_load_is_already_in_flight() {
    let mut loads = RepoLoadsInFlight::default();
    assert!(loads.request(LoadKind::WorktreeStatus));

    assert!(
        loads
            .request_primary_refresh_batch(test_log_request())
            .is_none()
    );
    assert!(!loads.is_in_flight(LoadKind::HeadBranch));
    assert!(loads.is_in_flight(LoadKind::WorktreeStatus));
    assert!(!loads.log_in_flight());
}

/// A scope change supersedes the walk in flight rather than queueing behind
/// it: on a large repository that walk runs for tens of seconds, and the
/// effects layer cancels it as the replacement is dispatched.
#[test]
fn request_log_scope_change_starts_immediately() {
    let mut loads = RepoLoadsInFlight::default();
    let first = loads
        .request_log(log_request(LogScope::FullReachable, None, None))
        .expect("first request starts");

    assert!(
        loads
            .request_log(log_request(
                LogScope::AllBranches,
                None,
                Some(test_cursor("older")),
            ))
            .is_some()
    );
    let latest = loads
        .request_log(log_request(LogScope::NoMerges, None, None))
        .expect("a scope change starts at once");

    // The superseded walks' replies are no longer the active one.
    assert!(!loads.is_active_log_reply(first));
    assert!(loads.is_active_log_reply(latest));
    // Nothing is left queued: the newest request is the one running.
    assert_eq!(
        loads.finish_log(loads.active_log_seq().unwrap(), |_| {}),
        None
    );
}

#[test]
fn request_log_same_scope_refresh_replaces_stale_pending_pagination() {
    let mut loads = RepoLoadsInFlight::default();
    let cursor = test_cursor("page-1");

    assert!(
        loads
            .request_log(log_request(LogScope::MergesOnly, None, None))
            .is_some()
    );
    assert!(
        loads
            .request_log(log_request(
                LogScope::MergesOnly,
                None,
                Some(cursor.clone())
            ))
            .is_none()
    );
    assert!(
        loads
            .request_log(log_request(LogScope::MergesOnly, None, None))
            .is_none()
    );

    assert_eq!(
        loads
            .finish_log(loads.active_log_seq().unwrap(), |_| {})
            .map(|(_, next)| next),
        Some(log_request(LogScope::MergesOnly, None, None))
    );
}

#[test]
fn request_log_author_change_starts_immediately_and_drops_pending_pagination() {
    let mut loads = RepoLoadsInFlight::default();

    assert!(
        loads
            .request_log(log_request(LogScope::MergesOnly, None, None))
            .is_some()
    );
    // A pagination request for the same scope+author is kept pending.
    assert!(
        loads
            .request_log(log_request(
                LogScope::MergesOnly,
                None,
                Some(test_cursor("page-1"))
            ))
            .is_none()
    );
    // Switching the author starts at once and drops that pagination, which
    // belonged to the previous filter.
    let latest = loads
        .request_log(log_request(LogScope::MergesOnly, Some("alice"), None))
        .expect("an author change starts at once");

    assert!(loads.is_active_log_reply(latest));
    assert_eq!(
        loads.finish_log(loads.active_log_seq().unwrap(), |_| {}),
        None
    );
}

/// Replies are matched against the walk that is actually running, and by
/// identity rather than by what it asked for: switching a filter away and
/// back leaves the second request looking exactly like the first.
#[test]
fn superseded_reply_is_not_the_active_one_even_when_it_asked_for_the_same_thing() {
    let mut loads = RepoLoadsInFlight::default();

    let first = loads
        .request_log(log_request(LogScope::NoMerges, None, None))
        .expect("first request starts");
    assert!(loads.is_active_log_reply(first));

    let alice = loads
        .request_log(log_request(LogScope::NoMerges, Some("alice"), None))
        .expect("an author change starts at once");
    assert!(!loads.is_active_log_reply(first));

    // Back to no filter: same scope, same author, same cursor as `first`.
    let again = loads
        .request_log(log_request(LogScope::NoMerges, None, None))
        .expect("clearing the filter starts at once");

    assert_ne!(first, again);
    assert!(!loads.is_active_log_reply(first));
    assert!(!loads.is_active_log_reply(alice));
    assert!(loads.is_active_log_reply(again));
}

#[test]
fn stale_log_completion_cannot_release_the_current_walk_or_promote_its_pending_request() {
    let mut loads = RepoLoadsInFlight::default();
    let first = loads.request_log(test_log_request()).unwrap();
    let replacement = log_request(LogScope::NoMerges, Some("alice"), None);
    let active = loads.request_log(replacement.clone()).unwrap();
    let mut pending = replacement;
    pending.cursor = Some(test_cursor("page-2"));
    assert!(loads.request_log(pending.clone()).is_none());

    let before = loads.clone();
    assert_eq!(
        loads.finish_log(first, |_| panic!("stale request promoted")),
        None
    );
    assert_eq!(loads, before);
    let (promoted, request) = loads.finish_log(active, |_| {}).unwrap();
    assert_eq!(request, pending);
    assert_ne!(promoted, active);
    assert_eq!(loads.active_log_seq(), Some(promoted));
    assert!(loads.active_log_is_load_more());
}

#[test]
fn set_spec_refreshes_session_workdir_key() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo-a"),
        },
    );
    assert_eq!(repo.session_workdir_key().as_ref(), "/tmp/repo-a");

    repo.set_spec(RepoSpec {
        workdir: PathBuf::from("/tmp/repo-b"),
    });

    assert_eq!(repo.spec.workdir, PathBuf::from("/tmp/repo-b"));
    assert_eq!(repo.session_workdir_key().as_ref(), "/tmp/repo-b");
}

#[test]
fn set_spec_forgets_the_watch_coverage_of_another_workdir() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo-a"),
        },
    );
    let unavailable = RepoWatchCoverage::Disabled(WatchDisabledReason::NativeUnavailable);
    repo.watch_coverage = unavailable;

    repo.set_spec(RepoSpec {
        workdir: PathBuf::from("/tmp/repo-a"),
    });
    assert_eq!(repo.watch_coverage, unavailable);

    repo.set_spec(RepoSpec {
        workdir: PathBuf::from("/tmp/repo-b"),
    });
    assert_eq!(repo.watch_coverage, RepoWatchCoverage::Unknown);
}

// --- Setter rev-bump tests ---

#[test]
fn set_status_bumps_status_rev() {
    let mut repo = new_repo();
    let before = repo.status_rev;
    repo.set_status(Loadable::Loading);
    assert_eq!(repo.status_rev, before + 1);
    repo.set_status(Loadable::Ready(Arc::new(RepoStatus::default())));
    assert_eq!(repo.status_rev, before + 2);
}

#[test]
fn split_status_setters_do_not_bump_legacy_status_rev() {
    let mut repo = new_repo();
    repo.set_status(Loadable::Loading);
    let status_rev = repo.status_rev;

    repo.set_worktree_status(Loadable::Ready(vec![file_status(
        "src/lib.rs",
        FileStatusKind::Modified,
    )]));
    assert_eq!(repo.status_rev, status_rev);

    repo.set_staged_status(Loadable::Ready(vec![file_status(
        "src/lib.rs",
        FileStatusKind::Added,
    )]));
    assert_eq!(repo.status_rev, status_rev);
}

#[test]
fn status_entry_for_path_prefers_split_lane_entries() {
    let mut repo = new_repo();
    repo.status = Loadable::Ready(Arc::new(RepoStatus {
        unstaged: std::sync::Arc::new(vec![file_status("legacy.rs", FileStatusKind::Modified)]),
        staged: std::sync::Arc::new(vec![file_status("legacy-stage.rs", FileStatusKind::Added)]),
    }));
    repo.status_rev = 1;
    repo.set_worktree_status(Loadable::Ready(vec![file_status(
        "split.rs",
        FileStatusKind::Deleted,
    )]));

    let entry = repo
        .status_entry_for_path(DiffArea::Unstaged, std::path::Path::new("split.rs"))
        .expect("split lane entry");
    assert_eq!(entry.kind, FileStatusKind::Deleted);
    assert!(
        repo.status_entry_for_path(DiffArea::Unstaged, std::path::Path::new("legacy.rs"))
            .is_none()
    );
}

#[test]
fn nothing_to_commit_depends_on_staged_entries_not_unstaged_work() {
    let mut repo = new_repo();
    repo.set_staged_status(Loadable::Ready(vec![]));
    repo.set_worktree_status(Loadable::Ready(vec![file_status(
        "unstaged.rs",
        FileStatusKind::Modified,
    )]));

    assert!(repo.nothing_to_commit());

    repo.set_staged_status(Loadable::Ready(vec![file_status(
        "staged.rs",
        FileStatusKind::Added,
    )]));
    assert!(!repo.nothing_to_commit());
}

#[test]
fn nothing_to_commit_keeps_pending_merge_commit_available() {
    let mut repo = new_repo();
    repo.set_staged_status(Loadable::Ready(vec![]));
    repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".to_string()));

    assert!(!repo.nothing_to_commit());
}

#[test]
fn history_rewrite_busy_tracks_every_blocking_operation() {
    let repo = new_repo();
    assert!(!repo.history_rewrite_busy());

    let mut repo = new_repo();
    repo.local_actions_in_flight = 1;
    assert!(repo.history_rewrite_busy());

    for state in [
        SequencerState::CherryPick,
        SequencerState::RebaseOrApply,
        SequencerState::Revert,
    ] {
        let mut repo = new_repo();
        repo.sequencer_state = Loadable::Ready(state);
        assert!(repo.history_rewrite_busy(), "sequencer {state:?}");
    }
    let mut repo = new_repo();
    repo.sequencer_state = Loadable::Ready(SequencerState::None);
    assert!(!repo.history_rewrite_busy());

    let mut repo = new_repo();
    repo.rebase_in_progress = Loadable::Ready(true);
    assert!(repo.history_rewrite_busy());

    let mut repo = new_repo();
    repo.merge_commit_message = Loadable::Ready(Some("Merge branch 'topic'".to_string()));
    assert!(repo.history_rewrite_busy());
    repo.merge_commit_message = Loadable::Ready(None);
    assert!(!repo.history_rewrite_busy());
}

#[test]
fn status_cache_rev_changes_with_split_lane_revisions() {
    let mut repo = new_repo();
    let initial = repo.status_cache_rev();
    repo.set_worktree_status(Loadable::Loading);
    let after_worktree = repo.status_cache_rev();
    assert_ne!(after_worktree, initial);

    repo.set_staged_status(Loadable::Loading);
    assert_ne!(repo.status_cache_rev(), after_worktree);
}

#[test]
fn set_log_bumps_log_rev() {
    let mut repo = new_repo();
    let before = repo.history_state.log_rev;
    repo.set_log(Loadable::Loading);
    assert_eq!(repo.history_state.log_rev, before + 1);
}

#[test]
fn retain_log_while_loading_keeps_ready_log_alive_until_next_log_state() {
    let mut repo = new_repo();
    let page = Arc::new(LogPage {
        commits: vec![Commit {
            id: CommitId("c1".into()),
            parent_ids: gitcomet_core::domain::CommitParentIds::new(),
            summary: "s1".into(),
            author: "a".into(),
            time: SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    });
    repo.set_log(Loadable::Ready(Arc::clone(&page)));

    repo.retain_log_while_loading();
    repo.set_log(Loadable::Loading);

    let retained = repo
        .history_state
        .retained_log_while_loading
        .as_ref()
        .expect("ready log should stay retained while loading");
    assert!(Arc::ptr_eq(retained, &page));

    repo.set_log(Loadable::Ready(Arc::new(LogPage {
        commits: Vec::new(),
        next_cursor: None,
    })));

    assert!(repo.history_state.retained_log_while_loading.is_none());
}

#[test]
fn set_log_loading_more_bumps_log_rev() {
    let mut repo = new_repo();
    let before = repo.history_state.log_rev;
    repo.set_log_loading_more(true);
    assert_eq!(repo.history_state.log_rev, before + 1);
    repo.set_log_loading_more(false);
    assert_eq!(repo.history_state.log_rev, before + 2);
}

#[test]
fn set_log_scope_bumps_log_rev() {
    let mut repo = new_repo();
    let before = repo.history_state.log_rev;
    repo.set_log_scope(LogScope::AllBranches);
    assert_eq!(repo.history_state.log_rev, before + 1);
}

#[test]
fn set_selected_commit_bumps_selected_commit_rev() {
    let mut repo = new_repo();
    let before = repo.history_state.selected_commit_rev;
    repo.set_selected_commit(Some(CommitId("abc".into())));
    assert_eq!(repo.history_state.selected_commit_rev, before + 1);
    repo.set_selected_commit(None);
    assert_eq!(repo.history_state.selected_commit_rev, before + 2);
}

#[test]
fn set_commit_details_bumps_commit_details_rev() {
    let mut repo = new_repo();
    let before = repo.history_state.commit_details_rev;
    repo.set_commit_details(Loadable::Loading);
    assert_eq!(repo.history_state.commit_details_rev, before + 1);
}

#[test]
fn set_merge_commit_message_bumps_merge_message_rev() {
    let mut repo = new_repo();
    let before = repo.merge_message_rev;
    repo.set_merge_commit_message(Loadable::Ready(Some("merge".to_string())));
    assert_eq!(repo.merge_message_rev, before + 1);
}

#[test]
fn set_rebase_in_progress_bumps_merge_message_rev() {
    let mut repo = new_repo();
    let before = repo.merge_message_rev;
    repo.set_rebase_in_progress(Loadable::Ready(true));
    assert_eq!(repo.merge_message_rev, before + 1);
}

#[test]
fn merge_message_and_rebase_share_same_rev_counter() {
    let mut repo = new_repo();
    let before = repo.merge_message_rev;
    repo.set_merge_commit_message(Loadable::Ready(None));
    repo.set_rebase_in_progress(Loadable::Ready(false));
    assert_eq!(repo.merge_message_rev, before + 2);
}

#[test]
fn set_upstream_divergence_bumps_upstream_divergence_rev() {
    let mut repo = new_repo();
    let before = repo.upstream_divergence_rev;
    repo.set_upstream_divergence(Loadable::Loading);
    assert_eq!(repo.upstream_divergence_rev, before + 1);
}

#[test]
fn set_open_bumps_open_rev() {
    let mut repo = new_repo();
    let before = repo.open_rev;
    repo.set_open(Loadable::Ready(()));
    assert_eq!(repo.open_rev, before + 1);
}

#[test]
fn set_conflict_file_path_bumps_conflict_rev() {
    let mut repo = new_repo();
    let before = repo.conflict_state.conflict_rev;
    repo.set_conflict_file_path(Some(PathBuf::from("file.rs")));
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);
}

#[test]
fn set_conflict_file_bumps_conflict_rev() {
    let mut repo = new_repo();
    let before = repo.conflict_state.conflict_rev;
    repo.set_conflict_file(Loadable::Loading);
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);
}

#[test]
fn conflict_file_path_and_file_share_same_rev_counter() {
    let mut repo = new_repo();
    let before = repo.conflict_state.conflict_rev;
    repo.set_conflict_file_path(Some(PathBuf::from("a.rs")));
    repo.set_conflict_file(Loadable::Loading);
    assert_eq!(repo.conflict_state.conflict_rev, before + 2);
}

#[test]
fn set_conflict_file_load_mode_bumps_conflict_rev_only_on_change() {
    let mut repo = new_repo();
    let before = repo.conflict_state.conflict_rev;
    repo.set_conflict_file_load_mode(ConflictFileLoadMode::Full);
    assert_eq!(
        repo.conflict_state.conflict_file_load_mode,
        ConflictFileLoadMode::Full
    );
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);

    repo.set_conflict_file_load_mode(ConflictFileLoadMode::Full);
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);
}

#[test]
fn set_conflict_hide_resolved_bumps_conflict_rev_only_on_change() {
    let mut repo = new_repo();
    let before = repo.conflict_state.conflict_rev;
    repo.set_conflict_hide_resolved(true);
    assert!(repo.conflict_state.conflict_hide_resolved);
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);
    repo.set_conflict_hide_resolved(true);
    assert_eq!(repo.conflict_state.conflict_rev, before + 1);
    repo.set_conflict_hide_resolved(false);
    assert!(!repo.conflict_state.conflict_hide_resolved);
    assert_eq!(repo.conflict_state.conflict_rev, before + 2);
}

#[test]
fn bump_diff_state_rev_increments() {
    let mut repo = new_repo();
    let before = repo.diff_state.diff_state_rev;
    repo.bump_diff_state_rev();
    assert_eq!(repo.diff_state.diff_state_rev, before + 1);
    repo.bump_diff_state_rev();
    assert_eq!(repo.diff_state.diff_state_rev, before + 2);
}

#[test]
fn set_diff_target_bumps_target_rev_only_on_change() {
    let mut repo = new_repo();
    let target = DiffTarget::working_tree(PathBuf::from("src/lib.rs"), DiffArea::Unstaged);

    repo.set_diff_target(Some(target.clone()));
    assert_eq!(repo.diff_state.diff_target, Some(target.clone()));
    assert_eq!(repo.diff_state.diff_target_rev, 1);

    repo.set_diff_target(Some(target));
    assert_eq!(repo.diff_state.diff_target_rev, 1);

    repo.set_diff_target(None);
    assert!(repo.diff_state.diff_target.is_none());
    assert_eq!(repo.diff_state.diff_target_rev, 2);
}

#[test]
fn bump_ops_rev_increments() {
    let mut repo = new_repo();
    let before = repo.ops_rev;
    repo.bump_ops_rev();
    assert_eq!(repo.ops_rev, before + 1);
    repo.bump_ops_rev();
    assert_eq!(repo.ops_rev, before + 2);
}

#[test]
fn git_operation_in_flight_counts_commands_that_can_write_the_worktree() {
    let mut repo = new_repo();
    assert!(!repo.git_operation_in_flight());
    for set in [
        |repo: &mut RepoState| repo.sequencer_actions_in_flight = 1,
        |repo: &mut RepoState| repo.worktree_pull_in_flight = 1,
        |repo: &mut RepoState| repo.commit_in_flight = 1,
    ] {
        let mut repo = new_repo();
        set(&mut repo);
        assert!(repo.git_operation_in_flight());
    }
    // A fetch, a push, staging, an editor save: none writes the checkout
    // behind the user's back.
    repo.pull_in_flight = 1;
    repo.push_in_flight = 1;
    repo.worktrees_in_flight = 1;
    repo.local_actions_in_flight = 1;
    assert!(!repo.git_operation_in_flight());
}

// --- Equality-guard tests: setters that skip rev bump on no-change ---

#[test]
fn set_head_branch_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_head_branch(Loadable::Ready("main".to_string()));
    let rev_after_first = repo.head_branch_rev;
    repo.set_head_branch(Loadable::Ready("main".to_string()));
    assert_eq!(
        repo.head_branch_rev, rev_after_first,
        "rev should not bump for same value"
    );
}

#[test]
fn set_head_branch_bumps_rev_when_changed() {
    let mut repo = new_repo();
    repo.set_head_branch(Loadable::Ready("main".to_string()));
    let rev_after_first = repo.head_branch_rev;
    repo.set_head_branch(Loadable::Ready("develop".to_string()));
    assert_eq!(repo.head_branch_rev, rev_after_first + 1);
}

#[test]
fn branch_sidebar_cache_rev_falls_back_to_component_revisions() {
    let mut repo = new_repo();
    let initial = repo.branch_sidebar_cache_rev();
    repo.branches_rev = 1;
    assert_ne!(repo.branch_sidebar_cache_rev(), initial);
}

#[test]
fn branch_sidebar_cache_rev_bumps_only_for_relevant_changes() {
    let mut repo = new_repo();
    let initial = repo.branch_sidebar_cache_rev();

    repo.set_head_branch(Loadable::Ready("main".to_string()));
    let after_head = repo.branch_sidebar_cache_rev();
    assert_ne!(after_head, initial);

    repo.set_head_branch(Loadable::Ready("main".to_string()));
    assert_eq!(repo.branch_sidebar_cache_rev(), after_head);

    repo.set_worktrees(Loadable::Loading);
    assert_ne!(repo.branch_sidebar_cache_rev(), after_head);
}

/// The sidebar lists the tags, so its cached rows go stale with the list.
#[test]
fn a_changed_tag_list_invalidates_the_sidebar_rows() {
    let mut repo = new_repo();
    // Past the first bump the revision no longer derives from the lanes' own.
    repo.set_head_branch(Loadable::Ready("main".to_string()));
    let before = repo.branch_sidebar_cache_rev();
    let tags = || {
        Loadable::Ready(vec![Tag {
            name: "v1.0".to_string(),
            target: CommitId("abc123".into()),
            created: None,
        }])
    };

    repo.set_tags(tags());
    let after = repo.branch_sidebar_cache_rev();
    assert_ne!(after, before);

    repo.set_tags(tags());
    assert_eq!(repo.branch_sidebar_cache_rev(), after);
}

#[test]
fn local_branch_lookup_resolves_head_in_sorted_and_unsorted_refs() {
    let mut repo = new_repo();
    let branch = |name: &str| Branch {
        name: name.into(),
        target: CommitId(format!("tip-{name}").into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    repo.set_head_branch(Loadable::Ready("z".into()));
    assert!(repo.current_local_branch().is_none());
    for refs in [["a", "b", "z"], ["z", "b", "a"]] {
        repo.set_branches(Loadable::Ready(refs.map(branch).to_vec()));
        assert_eq!(repo.head_commit_id(), Some(branch("z").target));
        assert_eq!(repo.local_branch("a"), Some(&branch("a")));
        assert!(repo.local_branch("unknown").is_none());
    }
    repo.set_head_branch(Loadable::Ready("HEAD".into()));
    let detached = CommitId("detached".into());
    repo.set_detached_head_commit(Some(detached.clone()));
    assert!(repo.current_local_branch().is_none());
    assert_eq!(repo.head_commit_id(), Some(detached));
}

#[test]
fn set_detached_head_commit_updates_only_on_change() {
    let mut repo = new_repo();
    let head = CommitId("abc123".into());
    repo.set_detached_head_commit(Some(head.clone()));
    assert_eq!(repo.detached_head_commit, Some(head.clone()));

    repo.set_detached_head_commit(Some(head.clone()));
    assert_eq!(repo.detached_head_commit, Some(head));

    repo.set_detached_head_commit(None);
    assert!(repo.detached_head_commit.is_none());
}

#[test]
fn set_branches_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_branches(Loadable::NotLoaded);
    let rev = repo.branches_rev;
    repo.set_branches(Loadable::NotLoaded);
    assert_eq!(
        repo.branches_rev, rev,
        "rev should not bump for same Loadable variant"
    );
}

#[test]
fn set_tags_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_tags(Loadable::NotLoaded);
    let rev = repo.tags_rev;
    repo.set_tags(Loadable::NotLoaded);
    assert_eq!(repo.tags_rev, rev);
}

#[test]
fn default_branch_push_warning_uses_the_destinations_full_name_and_own_remote() {
    let mut repo = new_repo();
    assert!(!repo.warns_on_default_branch_push("topic", "origin", "dev"));
    let remote = |name: &str, default: Option<&str>| Remote {
        name: name.into(),
        url: None,
        default_branch: default.map(str::to_owned),
    };
    repo.set_remotes(Loadable::Ready(vec![
        remote("origin", Some("dev")),
        remote("upstream", Some("trunk")),
        remote("fork", Some("release/stable")),
        remote("unknown", None),
    ]));
    for (local, remote, branch, expected) in [
        ("feat/foo_bar", "origin", "dev", true),
        ("dev", "origin", "dev", false),
        ("Dev", "origin", "dev", true),
        ("feature/login", "upstream", "trunk", true),
        ("feature/login", "upstream", "dev", false),
        ("release/stable", "fork", "release/stable", false),
        ("stable", "fork", "release/stable", true),
        ("feature/login", "origin", "testing", false),
        ("feature/login", "unknown", "main", false),
        ("feature/login", "missing", "dev", false),
    ] {
        assert_eq!(
            repo.warns_on_default_branch_push(local, remote, branch),
            expected,
            "{local} → {remote}/{branch}"
        );
    }
    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: repo.repository_key(),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            warn_on_default_branch_push: false,
            ..Default::default()
        }),
    });
    assert!(!repo.warns_on_default_branch_push("topic", "origin", "dev"));
}

#[test]
fn set_remotes_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_remotes(Loadable::Loading);
    let rev = repo.remotes_rev;
    repo.set_remotes(Loadable::Loading);
    assert_eq!(repo.remotes_rev, rev);
}

#[test]
fn set_stashes_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_stashes(Loadable::Loading);
    let rev = repo.stashes_rev;
    repo.set_stashes(Loadable::Loading);
    assert_eq!(repo.stashes_rev, rev);
}

/// The reflog panel keys its filtered-row cache on `reflog_rev`, so the rev
/// has to bump on every content change and stay put otherwise — a spurious
/// bump rebuilds the row list on every poll, a missing one shows stale rows.
#[test]
fn set_reflog_bumps_rev_only_when_the_entries_change() {
    let mut repo = new_repo();
    let before = repo.reflog_rev;

    repo.set_reflog(Loadable::Loading);
    assert_eq!(repo.reflog_rev, before + 1);
    repo.set_reflog(Loadable::Loading);
    assert_eq!(repo.reflog_rev, before + 1);

    let entry = ReflogEntry {
        index: 0,
        new_id: CommitId("abc".into()),
        message: "commit: initial".into(),
        time: None,
        selector: "HEAD@{0}".into(),
        author: "Jane Doe".into(),
    };
    repo.set_reflog(Loadable::Ready(vec![entry.clone()]));
    let ready_rev = repo.reflog_rev;
    assert_eq!(ready_rev, before + 2);

    // Same entries arriving again (a poll that found nothing new) must not
    // invalidate the panel's cache.
    repo.set_reflog(Loadable::Ready(vec![entry]));
    assert_eq!(repo.reflog_rev, ready_rev);
}

#[test]
fn set_ref_metadata_bumps_rev_when_changed_and_not_otherwise() {
    let mut repo = new_repo();
    let before = repo.ref_metadata_rev;
    repo.set_ref_metadata(Loadable::Loading);
    assert_eq!(repo.ref_metadata_rev, before + 1);
    repo.set_ref_metadata(Loadable::Loading);
    assert_eq!(
        repo.ref_metadata_rev,
        before + 1,
        "rev should not bump for an unchanged value"
    );
    repo.set_ref_metadata(Loadable::Ready(Arc::new(FxHashMap::default())));
    assert_eq!(repo.ref_metadata_rev, before + 2);
}

#[test]
fn set_branches_invalidates_cached_ref_metadata() {
    let mut repo = new_repo();
    repo.set_ref_metadata(Loadable::Ready(Arc::new(FxHashMap::from_iter([(
        "main".to_string(),
        RefMetadata {
            author: "Ada".to_string(),
            committed_at: 1,
            summary: "first".to_string(),
        },
    )]))));
    assert!(matches!(repo.ref_metadata, Loadable::Ready(_)));

    repo.set_branches(Loadable::Ready(vec![]));

    assert!(
        matches!(repo.ref_metadata, Loadable::NotLoaded),
        "metadata must not outlive the ref list it describes"
    );
}

#[test]
fn set_remote_branches_invalidates_cached_ref_metadata() {
    let mut repo = new_repo();
    repo.set_ref_metadata(Loadable::Ready(Arc::new(FxHashMap::default())));

    repo.set_remote_branches(Loadable::Ready(vec![]));

    assert!(matches!(repo.ref_metadata, Loadable::NotLoaded));
}

#[test]
fn unchanged_branches_do_not_invalidate_ref_metadata() {
    // The branch setters early-return when nothing changed, so a background
    // refresh that finds the same refs must leave the cache alone.
    let mut repo = new_repo();
    repo.set_branches(Loadable::Ready(vec![]));
    repo.set_ref_metadata(Loadable::Ready(Arc::new(FxHashMap::default())));
    let rev = repo.ref_metadata_rev;

    repo.set_branches(Loadable::Ready(vec![]));

    assert!(matches!(repo.ref_metadata, Loadable::Ready(_)));
    assert_eq!(repo.ref_metadata_rev, rev);
}

#[test]
fn set_worktrees_bumps_rev_when_changed() {
    let mut repo = new_repo();
    let before = repo.worktrees_rev;
    repo.set_worktrees(Loadable::Loading);
    assert_eq!(repo.worktrees_rev, before + 1);
    repo.set_worktrees(Loadable::Ready(vec![]));
    assert_eq!(repo.worktrees_rev, before + 2);
}

#[test]
fn set_submodules_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_submodules(Loadable::Loading);
    let rev = repo.submodules_rev;
    repo.set_submodules(Loadable::Loading);
    assert_eq!(repo.submodules_rev, rev);
}

#[test]
fn set_status_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_status(Loadable::Loading);
    let rev = repo.status_rev;
    repo.set_status(Loadable::Loading);
    assert_eq!(repo.status_rev, rev);
}

#[test]
fn set_log_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_log(Loadable::Loading);
    let rev = repo.history_state.log_rev;
    repo.set_log(Loadable::Loading);
    assert_eq!(repo.history_state.log_rev, rev);
}

#[test]
fn set_log_loading_more_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_log_loading_more(true);
    let rev = repo.history_state.log_rev;
    repo.set_log_loading_more(true);
    assert_eq!(repo.history_state.log_rev, rev);
}

#[test]
fn set_log_scope_skips_rev_bump_when_unchanged() {
    let mut repo = new_repo();
    repo.set_log_scope(LogScope::AllBranches);
    let rev = repo.history_state.log_rev;
    repo.set_log_scope(LogScope::AllBranches);
    assert_eq!(repo.history_state.log_rev, rev);
}

// --- Isolation tests: one setter does not bump another's rev ---

#[test]
fn setters_only_bump_their_own_rev_counter() {
    let mut repo = new_repo();
    let snap = (
        repo.status_rev,
        repo.history_state.log_rev,
        repo.history_state.selected_commit_rev,
        repo.history_state.commit_details_rev,
        repo.merge_message_rev,
        repo.upstream_divergence_rev,
        repo.open_rev,
        repo.conflict_state.conflict_rev,
        repo.diff_state.diff_target_rev,
        repo.diff_state.diff_state_rev,
        repo.ops_rev,
    );

    repo.set_status(Loadable::Loading);
    assert_eq!(repo.status_rev, snap.0 + 1);
    assert_eq!(repo.history_state.log_rev, snap.1);
    assert_eq!(repo.history_state.selected_commit_rev, snap.2);
    assert_eq!(repo.history_state.commit_details_rev, snap.3);
    assert_eq!(repo.merge_message_rev, snap.4);
    assert_eq!(repo.upstream_divergence_rev, snap.5);
    assert_eq!(repo.open_rev, snap.6);
    assert_eq!(repo.conflict_state.conflict_rev, snap.7);
    assert_eq!(repo.diff_state.diff_target_rev, snap.8);
    assert_eq!(repo.diff_state.diff_state_rev, snap.9);
    assert_eq!(repo.ops_rev, snap.10);
}

#[test]
fn all_rev_counters_start_at_zero() {
    let repo = new_repo();
    assert_eq!(repo.status_rev, 0);
    assert_eq!(repo.history_state.log_rev, 0);
    assert_eq!(repo.history_state.selected_commit_rev, 0);
    assert_eq!(repo.history_state.commit_details_rev, 0);
    assert_eq!(repo.merge_message_rev, 0);
    assert_eq!(repo.upstream_divergence_rev, 0);
    assert_eq!(repo.open_rev, 0);
    assert_eq!(repo.conflict_state.conflict_rev, 0);
    assert_eq!(repo.diff_state.diff_target_rev, 0);
    assert_eq!(repo.diff_state.diff_state_rev, 0);
    assert_eq!(repo.ops_rev, 0);
    assert_eq!(repo.head_branch_rev, 0);
    assert_eq!(repo.branches_rev, 0);
    assert_eq!(repo.tags_rev, 0);
    assert_eq!(repo.remotes_rev, 0);
    assert_eq!(repo.remote_branches_rev, 0);
    assert_eq!(repo.stashes_rev, 0);
    assert_eq!(repo.worktrees_rev, 0);
    assert_eq!(repo.submodules_rev, 0);
    assert_eq!(repo.branch_sidebar_rev, 0);
}

#[test]
fn grouped_state_defaults_are_initialized() {
    let repo = new_repo();
    assert_eq!(repo.history_state.history_scope, LogScope::FullReachable);
    assert!(matches!(repo.history_state.log, Loadable::NotLoaded));
    assert!(matches!(
        repo.history_state.file_history,
        Loadable::NotLoaded
    ));
    assert!(matches!(repo.diff_state.blame, Loadable::NotLoaded));

    assert!(repo.diff_state.diff_target.is_none());
    assert!(matches!(repo.diff_state.diff, Loadable::NotLoaded));
    assert!(matches!(repo.diff_state.diff_file, Loadable::NotLoaded));
    assert!(matches!(
        repo.diff_state.diff_file_image,
        Loadable::NotLoaded
    ));

    assert!(repo.conflict_state.conflict_file_path.is_none());
    assert!(matches!(
        repo.conflict_state.conflict_file,
        Loadable::NotLoaded
    ));
    assert!(repo.conflict_state.conflict_session.is_none());
    assert!(!repo.conflict_state.conflict_hide_resolved);
    assert!(repo.detached_head_commit.is_none());
    assert_eq!(repo.sidebar_data_request, SidebarDataRequest::default());
}

#[test]
fn loadable_ready_exposes_only_the_loaded_arm() {
    assert_eq!(Loadable::Ready(vec![1, 2, 3]).ready(), Some(&vec![1, 2, 3]));
    assert_eq!(Loadable::<Vec<u8>>::NotLoaded.ready(), None);
    assert_eq!(Loadable::<Vec<u8>>::Loading.ready(), None);
    assert_eq!(Loadable::<Vec<u8>>::Error("boom".into()).ready(), None);
}

/// Rows cache on these revs: an unchanged rescan must not bump them, and a
/// real change must.
#[test]
fn line_stats_revs_move_per_lane_only_when_that_lane_changes() {
    use gitcomet_core::domain::{LineStats, UncommittedLineStats};

    fn stats(staged: &[(&str, u32)], unstaged: &[(&str, u32)]) -> UncommittedLineStats {
        let build = |entries: &[(&str, u32)]| {
            entries
                .iter()
                .map(|(path, additions)| {
                    (
                        PathBuf::from(path),
                        LineStats::from((Some(*additions), Some(0))),
                    )
                })
                .collect()
        };
        UncommittedLineStats {
            staged: build(staged),
            unstaged: build(unstaged),
        }
    }

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/line-stats"),
        },
    );
    repo.set_uncommitted_line_stats(Loadable::Ready(Arc::new(stats(&[("a", 1)], &[("b", 2)]))));
    let (staged_rev, unstaged_rev) = (repo.staged_line_stats_rev, repo.unstaged_line_stats_rev);

    repo.set_uncommitted_line_stats(Loadable::Ready(Arc::new(stats(&[("a", 1)], &[("b", 2)]))));
    assert_eq!(repo.staged_line_stats_rev, staged_rev, "unchanged rescan");
    assert_eq!(
        repo.unstaged_line_stats_rev, unstaged_rev,
        "unchanged rescan"
    );

    repo.set_uncommitted_line_stats(Loadable::Ready(Arc::new(stats(&[("a", 9)], &[("b", 2)]))));
    assert_ne!(
        repo.staged_line_stats_rev, staged_rev,
        "staged lane changed"
    );
    assert_eq!(
        repo.unstaged_line_stats_rev, unstaged_rev,
        "the untouched lane keeps its rev so its rows are not rebuilt"
    );
}

fn diagnostic(message: &str) -> DiagnosticEntry {
    DiagnosticEntry {
        time: SystemTime::UNIX_EPOCH,
        kind: DiagnosticKind::Error,
        message: message.into(),
    }
}

fn messages(entries: &[DiagnosticEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.message.as_str()).collect()
}

#[test]
fn feedback_queues_number_entries_and_release_only_acknowledged_ones() {
    let mut feedback = RepoFeedbackState::default();
    for ix in 1..=6 {
        feedback.push_diagnostic(diagnostic(&format!("d{ix}")));
    }
    assert_eq!(messages(feedback.diagnostics_after(4)), ["d5", "d6"]);

    feedback.acknowledge(3, 0);
    assert_eq!(messages(&feedback.diagnostics), ["d4", "d5", "d6"]);
    // Dropped entries keep their numbers counted.
    assert_eq!(messages(feedback.diagnostics_after(4)), ["d5", "d6"]);
    assert!(feedback.diagnostics_after(6).is_empty());

    feedback.acknowledge(6, 0);
    assert!(feedback.diagnostics.is_empty());
    assert_eq!(feedback.diagnostics_seq, 6);
}

#[test]
fn feedback_numbers_from_before_a_restart_count_every_entry_as_new() {
    let mut feedback = RepoFeedbackState::default();
    feedback.push_diagnostic(diagnostic("new"));

    assert_eq!(messages(feedback.diagnostics_after(6)), ["new"]);
    feedback.acknowledge(6, 6);
    assert_eq!(messages(&feedback.diagnostics), ["new"]);
}

#[test]
fn history_remote_branches_leave_out_only_the_hidden_remotes() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/repo"),
        },
    );
    let branch = |remote: &str| RemoteBranch {
        remote: remote.into(),
        name: "main".into(),
        target: CommitId("c".into()),
    };
    let loaded = Arc::new(vec![
        branch("origin"),
        branch("upstream"),
        branch("origin2"),
    ]);
    repo.remote_branches = Loadable::Ready(Arc::clone(&loaded));
    assert!(
        Arc::ptr_eq(&repo.history_remote_branches(), &loaded),
        "nothing hidden shares the loaded list"
    );

    repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
        key: RepositoryKey::Worktree(PathBuf::from("/repo")),
        revision: 1,
        preferences: Arc::new(SharedRepositoryPreferences {
            history_hidden_remotes: ["origin".to_string()].into(),
            ..Default::default()
        }),
    });
    assert_eq!(
        *repo.history_remote_branches(),
        [branch("upstream"), branch("origin2")]
    );
    repo.remote_branches = Loadable::Loading;
    assert!(repo.history_remote_branches().is_empty());
}

fn commit_selection(ids: &[&str]) -> CommitMultiSelection {
    CommitMultiSelection {
        commits: Arc::new(ids.iter().map(|id| CommitId((*id).into())).collect()),
        ..Default::default()
    }
}

#[test]
fn toggling_the_working_tree_adds_and_removes_it_beside_commits() {
    let selection = commit_selection(&["c1"]);

    let paired = selection.toggle_working_tree(SelectedWorkingTree::Own);
    assert_eq!(paired.working_tree, Some(SelectedWorkingTree::Own));
    assert_eq!(paired.commits, selection.commits);
    assert_eq!(paired.row_count(), 2);
    assert!(!paired.is_multi(), "is_multi counts commits only");

    let unpaired = paired.toggle_working_tree(SelectedWorkingTree::Own);
    assert_eq!(unpaired, selection);
    assert_eq!(unpaired.row_count(), 1);
}

#[test]
fn the_working_tree_alone_is_the_default_selection() {
    let lone = CommitMultiSelection::default().toggle_working_tree(SelectedWorkingTree::Own);
    assert_eq!(lone, CommitMultiSelection::default());

    let paired = commit_selection(&["c1"]).toggle_working_tree(SelectedWorkingTree::Own);
    let (emptied, focus) = paired.select(
        CommitId("c1".into()),
        crate::msg::CommitSelectMode::Toggle,
        None,
        None,
        0,
    );
    assert_eq!(emptied, CommitMultiSelection::default());
    assert_eq!(focus, None);
}

#[test]
fn only_toggle_and_a_click_inside_the_selection_keep_the_working_tree() {
    use crate::msg::CommitSelectMode;
    let paired = commit_selection(&["c2", "c1"]).toggle_working_tree(SelectedWorkingTree::Own);
    let order = Some(vec![CommitId("c2".into()), CommitId("c1".into())]);
    let kept = |mode: CommitSelectMode, id: &str| {
        paired
            .select(CommitId(id.into()), mode, None, order.clone(), 0)
            .0
            .working_tree
    };

    assert_eq!(
        kept(CommitSelectMode::Toggle, "c1"),
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(
        kept(CommitSelectMode::Toggle, "c3"),
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(
        kept(CommitSelectMode::PreserveIfSelected, "c1"),
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(kept(CommitSelectMode::PreserveIfSelected, "c3"), None);
    assert_eq!(kept(CommitSelectMode::Single, "c1"), None);
    assert_eq!(kept(CommitSelectMode::Range, "c1"), None);
}

#[test]
fn seeding_puts_the_shown_working_tree_into_the_selection() {
    let selection = commit_selection(&["c1"]);
    assert_eq!(
        selection
            .clone()
            .seeded(Some(SelectedWorkingTree::Own))
            .working_tree,
        Some(SelectedWorkingTree::Own)
    );
    assert_eq!(selection.clone().seeded(None), selection);
}

#[test]
fn the_working_tree_is_shown_by_default_only_while_its_row_is_listed() {
    let mut repo = new_repo();
    assert!(!repo.shows_uncommitted_changes_row());
    assert_eq!(repo.shown_working_tree_selection(), None, "a clean tree");

    repo.set_worktree_status(Loadable::Ready(vec![file_status(
        "a.txt",
        FileStatusKind::Modified,
    )]));
    assert!(repo.shows_uncommitted_changes_row());
    assert_eq!(
        repo.shown_working_tree_selection(),
        Some(SelectedWorkingTree::Own)
    );

    repo.set_commit_multi_selection(commit_selection(&["c1"]));
    repo.set_selected_commit(Some(CommitId("c1".into())));
    assert_eq!(
        repo.shown_working_tree_selection(),
        None,
        "a selected commit"
    );

    repo.set_worktree_selection(Some(PathBuf::from("/tmp/linked")));
    assert_eq!(repo.shown_working_tree_selection(), None, "a worktree row");
}

#[test]
fn a_paired_working_tree_stays_shown_after_the_tree_goes_clean() {
    let mut repo = new_repo();
    repo.set_commit_multi_selection(
        commit_selection(&["c1"]).toggle_working_tree(SelectedWorkingTree::Own),
    );
    repo.set_selected_commit(Some(CommitId("c1".into())));

    assert!(!repo.shows_uncommitted_changes_row());
    assert_eq!(
        repo.shown_working_tree_selection(),
        Some(SelectedWorkingTree::Own)
    );
}

#[test]
fn a_bare_repository_lists_no_uncommitted_changes_row() {
    let mut repo = new_repo();
    repo.set_worktree_status(Loadable::Ready(vec![file_status(
        "a.txt",
        FileStatusKind::Modified,
    )]));
    repo.repository_mode = Some(RepositoryMode::Bare);
    assert!(!repo.shows_uncommitted_changes_row());
}

#[test]
fn nav_stack_entry_id_names_one_entry_until_it_is_dropped() {
    let mut stack = NavStack::<u32>::default();
    assert_eq!(stack.current_id(), None);

    stack.record(1);
    let first = stack.current_id().expect("an entry has an id");
    stack.record(2);
    let second = stack.current_id().expect("an entry has an id");
    assert_ne!(first, second);

    stack.reconcile(3, false);
    let rewritten = stack.current_id().unwrap();
    assert_ne!(rewritten, second);
    assert_eq!(stack.get(second), None);
    assert_eq!(stack.get(rewritten), Some(&3));

    // Stepping moves between the same entries.
    stack.step(ViewNavDir::Back);
    assert_eq!(stack.current_id(), Some(first));

    // A new entry after stepping back is neither of the two it replaces.
    stack.record(4);
    let third = stack.current_id().expect("an entry has an id");
    assert!(third != first && third != second);

    // The same stack shape after a clear is a different place.
    stack.clear();
    stack.record(1);
    let after_clear = stack.current_id().expect("an entry has an id");
    assert!(![first, second, rewritten, third].contains(&after_clear));
}

#[test]
fn nav_stack_entry_ids_survive_the_cap() {
    let mut stack = NavStack::<usize>::default();
    for entry in 0..NAV_HISTORY_CAP {
        stack.record(entry);
    }
    let last = stack.current_id();
    stack.record(NAV_HISTORY_CAP);
    assert_ne!(
        stack.current_id(),
        last,
        "the stack shape repeats; the id does not"
    );
    stack.step(ViewNavDir::Back);
    assert_eq!(stack.current_id(), last);
}

#[test]
fn nav_stack_fate_follows_a_step_through_rewrites_in_place_and_a_fold() {
    let mut stack = NavStack::<u32>::default();
    stack.record(1);
    let first = stack.current_id().unwrap();
    stack.record(2);
    let step = stack.current_id().unwrap();
    assert_eq!(stack.fate(step), EntryFate::Held);

    stack.reconcile(3, false);
    let rewritten = stack.current_id().unwrap();
    assert_eq!(stack.fate(step), EntryFate::Replaced(rewritten));
    stack.reconcile(4, false);
    let rewritten_again = stack.current_id().unwrap();
    assert_eq!(stack.fate(step), EntryFate::Replaced(rewritten_again));
    assert_eq!(stack.fate(rewritten), EntryFate::Replaced(rewritten_again));

    // A rewrite equal to the step before it folds into that step.
    stack.reconcile(1, false);
    assert_eq!(stack.current_id(), Some(first));
    for id in [step, rewritten, rewritten_again] {
        assert_eq!(stack.fate(id), EntryFate::Replaced(first));
    }
    assert_eq!(stack.fate(first), EntryFate::Held);
}

#[test]
fn nav_stack_clone_shares_its_entries_until_one_side_records() {
    let mut stack = NavStack::<u32>::default();
    stack.record(1);
    stack.record(2);
    let snapshot = stack.clone();
    assert!(stack.shares_entries_with(&snapshot));

    stack.record(3);

    assert_eq!(snapshot.entries().copied().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(stack.entries().copied().collect::<Vec<_>>(), [1, 2, 3]);
}

#[test]
fn nav_stack_fate_holds_a_retired_entry() {
    let mut stack = NavStack::<u32>::default();
    stack.record(1);
    let retired = stack.current_id().unwrap();
    stack.update_live_entries(None, |_| false);
    assert_eq!(stack.get(retired), None);
    assert_eq!(stack.fate(retired), EntryFate::Held);
}

#[test]
fn nav_stack_fate_drops_entries_and_their_replacements_once_gone() {
    let mut stack = NavStack::<usize>::default();
    stack.record(0);
    let evicted = stack.current_id().unwrap();
    for entry in 1..=NAV_HISTORY_CAP {
        stack.record(entry);
    }
    assert_eq!(
        stack.fate(evicted),
        EntryFate::Dropped,
        "evicted by the cap"
    );

    let mut stack = NavStack::<u32>::default();
    stack.record(1);
    stack.record(2);
    let step = stack.current_id().unwrap();
    stack.reconcile(3, false);
    let rewritten = stack.current_id().unwrap();
    stack.step(ViewNavDir::Back);
    stack.record(4);
    for id in [step, rewritten] {
        assert_eq!(stack.fate(id), EntryFate::Dropped, "a new step after Back");
    }

    let current = stack.current_id().unwrap();
    stack.reconcile(5, false);
    let rewritten = stack.current_id().unwrap();
    assert_eq!(stack.fate(current), EntryFate::Replaced(rewritten));
    stack.clear();
    for id in [current, rewritten] {
        assert_eq!(stack.fate(id), EntryFate::Dropped, "cleared");
    }
}

#[test]
fn nav_stack_fate_remembers_only_the_latest_replacements_of_a_step() {
    let mut stack = NavStack::<usize>::default();
    stack.record(0);
    let first = stack.current_id().unwrap();
    stack.reconcile(1, false);
    let second = stack.current_id().unwrap();
    for value in 2..=NAV_HISTORY_CAP + 1 {
        stack.reconcile(value, false);
    }
    let current = stack.current_id().unwrap();
    assert_eq!(stack.fate(first), EntryFate::Dropped);
    assert_eq!(stack.fate(second), EntryFate::Replaced(current));
}

#[test]
fn nav_stack_fate_leaves_an_id_issued_later_unjudged() {
    let mut stack = NavStack::<u32>::default();
    stack.record(1);
    let earlier = stack.clone();
    stack.record(2);
    let later = stack.current_id().unwrap();
    assert_eq!(earlier.fate(later), EntryFate::Unissued);
    assert_eq!(stack.fate(later), EntryFate::Held);
}

#[test]
fn nav_stack_fate_forgets_replacements_when_history_resets_on_open() {
    let mut stack = NavStack::<MainViewSnapshot>::default();
    stack.record(MainViewSnapshot::default());
    let root = stack.current_id().unwrap();
    stack.record(MainViewSnapshot {
        selected_commit: Some(CommitId("a".into())),
        ..MainViewSnapshot::default()
    });
    let step = stack.current_id().unwrap();
    stack.reconcile(MainViewSnapshot::default(), false);
    assert_eq!(stack.fate(step), EntryFate::Replaced(root));

    stack.reset_on_open(true);
    assert_eq!(stack.current_id(), Some(root));
    assert_eq!(stack.fate(step), EntryFate::Dropped);
}

//! Finding commits by the lines they changed. The scans are held and their
//! reports made by hand, so each stage of a long search can be looked at.
use super::dense::dense_index;
use super::*;
use components::QuickSearchStatus;
use gitcomet_core::history_find::HistoryFindTarget;

fn lines_query(text: &str) -> Option<HistoryFindQuery> {
    plain_query(text).map(|query| query.with_target(HistoryFindTarget::ChangedLines))
}

/// Opens the bar, turns the toggle on and searches for `text`.
fn open_and_find_lines(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    store: &AppStore,
    text: &str,
) -> u64 {
    open_find_with_shortcut(cx, view);
    click(cx, CHANGED_LINES);
    type_query(cx, text);
    wait_for_find_request(cx, view, store, lines_query(text))
}

/// Reports `raw_rows` as the matches among the raw rows before `searched`.
fn report_lines(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    store: &AppStore,
    raw_rows: &[usize],
    searched: usize,
) {
    let index = store_find(store).index.unwrap().upgrade().unwrap();
    let projection = gitcomet_core::history_index::HistoryProjection::for_stashes(
        index,
        &[],
        &CancellationToken::new(),
    )
    .unwrap();
    let chunk = scan_chunk(store, raw_rows, false).searched_before(searched, &projection);
    report_scan(cx, view, store, Ok(chunk));
}

fn find_tooltip(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> Option<SharedString> {
    cx.update(|_window, app| {
        history_view(view, app).update(app, |history, _| history.history_find_status_tooltip())
    })
}

#[gpui::test]
fn the_toggle_searches_what_commits_changed(cx: &mut gpui::TestAppContext) {
    let (view, store, cx, backend) = mount_indexed_find_fixture(cx, ScanMode::Hold);
    open_and_find(cx, &view, &store, "fix");
    report_matches(cx, &view, &store, &ALL_FIX_ROWS, true);
    wait_for_selection(cx, &view, &store, &indexed_find_id(0));

    let toggle = cx.debug_bounds(CHANGED_LINES);
    click(cx, CHANGED_LINES);
    assert!(find_input_is_focused(cx, &view), "the toggle keeps focus");
    assert_eq!(
        cx.debug_bounds(CHANGED_LINES),
        toggle,
        "a second click undoes"
    );
    wait_for_find_request(cx, &view, &store, lines_query("fix"));
    wait_until(cx, "the scan to restart", |_| backend.scans_started() == 2);
    assert_eq!(find_label(cx, &view), "Searching…");

    report_lines(cx, &view, &store, &[], 300);
    assert_eq!(find_label(cx, &view), "49% searched");
    report_lines(cx, &view, &store, &[310, 320], 360);
    wait_for_selection(cx, &view, &store, &indexed_find_id(310));
    assert_eq!(find_label(cx, &view), "1/2+, 59% searched");
    step_to(cx, &view, &store, "enter", 320, "2/2+, 59% searched");
    report_lines(cx, &view, &store, &[], INDEXED_ROWS + 1);
    assert_eq!(find_label(cx, &view), "2/2+, 99% searched");
    report_matches(cx, &view, &store, &[400], true);
    assert_eq!(find_label(cx, &view), "2/3");

    click(cx, CHANGED_LINES);
    wait_for_find_request(cx, &view, &store, plain_query("fix"));
}

#[gpui::test]
fn a_row_fades_once_it_was_searched_and_did_not_match(cx: &mut gpui::TestAppContext) {
    let (view, store, cx, _backend) = mount_indexed_find_fixture(cx, ScanMode::Hold);
    open_and_find_lines(cx, &view, &store, "fix");
    let dimmed = |cx: &mut gpui::VisualTestContext| indexed_dimmed_rows(cx, &view, 0..12);
    assert_eq!(dimmed(cx), [0; 0], "no row was searched");

    report_lines(cx, &view, &store, &[3, 5], 8);
    wait_for_selection(cx, &view, &store, &indexed_find_id(3));
    assert_eq!(dimmed(cx), [0, 1, 2, 4, 6, 7]);
    let other_rows = cx.update(|_window, app| {
        history_view(&view, app)
            .read(app)
            .history_find_dims_other_rows()
    });
    assert!(!other_rows, "uncommitted changes were not searched");

    retype_query(cx, "fixes");
    wait_for_find_request(cx, &view, &store, lines_query("fixes"));
    assert_eq!(dimmed(cx), [0; 0], "a new query has no answers yet");
    report_matches(cx, &view, &store, &[5], true);
    wait_for_selection(cx, &view, &store, &indexed_find_id(5));
    assert_eq!(dimmed(cx), [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11]);
}

/// Too many matches to move onto a new list, so only the answer kept apart
/// from it can tell a match from a miss.
const MANY_ROWS: usize = 50_300;

fn all_but(count: usize, missing: [usize; 2]) -> Vec<usize> {
    (0..count).filter(|row| !missing.contains(row)).collect()
}

#[gpui::test]
fn a_restarted_search_keeps_the_answers_it_has_not_reached(cx: &mut gpui::TestAppContext) {
    // Raw row 1 is a hidden stash helper, so each row below shows one higher.
    let (index, commits) = dense_index(MANY_ROWS, true);
    let (view, store, cx, backend) = mount_indexed_find_history(cx, ScanMode::Hold, index, commits);
    let generation = open_and_find_lines(cx, &view, &store, "needle");
    wait_until(cx, "the scan", |_| backend.scans_started() == 1);
    report_matches(cx, &view, &store, &all_but(MANY_ROWS, [5, 9]), true);
    let dimmed = |cx: &mut gpui::VisualTestContext| indexed_dimmed_rows(cx, &view, 0..12);
    assert_eq!(dimmed(cx), [4, 8]);

    store.dispatch(Msg::HistoryFind(HistoryFindMsg::Find {
        repo_id: FIND_REPO_ID,
        request: None,
    }));
    wait_for_store(cx, &view, "the interrupted search to restart", || {
        store_find(&store).generation() == generation + 2
    });
    assert_eq!(find_label(cx, &view), "Searching…");
    assert_eq!(dimmed(cx), [4, 8]);
    report_lines(cx, &view, &store, &[0, 2, 3, 4, 6], 7);
    assert_eq!(dimmed(cx), [4, 8], "row 8 has only its earlier answer");

    let generation = store_find(&store).generation();
    let mut state = (*store.snapshot()).clone();
    state.repos[0].stashes = Loadable::Ready(Arc::new(Vec::new()));
    state.repos[0].stashes_rev += 1;
    let revision = state.repos[0].stashes_rev;
    store.replace_snapshot_for_test(Arc::new(state));
    wait_until(cx, "the search with other stashes", |cx| {
        sync_view_with_store(cx, &view);
        let search = store_find(&store);
        search.stashes_rev == revision && search.generation() > generation
    });
    assert_eq!(dimmed(cx), [4, 8], "the finished answer still counts");
}

#[gpui::test]
fn a_refreshed_history_keeps_the_answers_by_commit(cx: &mut gpui::TestAppContext) {
    let (index, commits) = dense_index(MANY_ROWS, false);
    let (view, store, cx, backend) = mount_indexed_find_history(cx, ScanMode::Hold, index, commits);
    open_and_find_lines(cx, &view, &store, "needle");
    report_matches(cx, &view, &store, &all_but(MANY_ROWS, [5, 9]), true);
    let dimmed = |cx: &mut gpui::VisualTestContext| indexed_dimmed_rows(cx, &view, 0..12);
    assert_eq!(dimmed(cx), [5, 9]);

    let (fetched, commits) = dense_index(MANY_ROWS + 1, false);
    *backend.0.commits.write().unwrap() = commits;
    show_index(cx, &view, &store, &fetched);
    assert_eq!(find_label(cx, &view), "Searching…");
    assert_eq!(dimmed(cx), [6, 10], "the new commit on top has no answer");

    report_lines(cx, &view, &store, &[1], 3);
    assert_eq!(dimmed(cx), [0, 2, 6, 10]);
}

#[gpui::test]
fn new_commits_are_answered_while_the_rest_keeps_its_answer(cx: &mut gpui::TestAppContext) {
    let (index, commits) = dense_index(200, false);
    let (view, store, cx, backend) = mount_indexed_find_history(cx, ScanMode::Hold, index, commits);
    open_and_find_lines(cx, &view, &store, "needle");
    report_matches(cx, &view, &store, &[8, 150], true);
    // Ids count up from the oldest commit.
    let first_match = indexed_find_id(INDEXED_ROWS - (200 - 8));
    wait_for_selection(cx, &view, &store, &first_match);

    let (fetched, commits) = dense_index(204, false);
    *backend.0.commits.write().unwrap() = commits;
    show_index(cx, &view, &store, &fetched);
    assert_eq!(find_label(cx, &view), "1/2+, 0% searched");
    report_lines(cx, &view, &store, &[2], 4);
    assert_eq!(find_matches(cx, &view), [2, 12, 154]);
    assert_eq!(find_label(cx, &view), "2/3+, 1% searched");
    let dimmed = indexed_dimmed_rows(cx, &view, 0..6);
    assert_eq!(dimmed, [0, 1, 3, 4, 5]);

    // Another fetch before the scan ends.
    let (fetched, commits) = dense_index(206, false);
    *backend.0.commits.write().unwrap() = commits;
    show_index(cx, &view, &store, &fetched);
    assert_eq!(find_matches(cx, &view), [4, 14, 156]);
    report_lines(cx, &view, &store, &[4], 100);
    assert_eq!(
        find_matches(cx, &view),
        [4, 156],
        "a row the scan passed has its own answer"
    );
}

#[gpui::test]
fn unread_file_contents_are_told_apart_from_a_failed_search(cx: &mut gpui::TestAppContext) {
    let (view, store, cx, _backend) = mount_indexed_find_fixture(cx, ScanMode::Hold);
    open_and_find_lines(cx, &view, &store, "fix");
    report_lines(cx, &view, &store, &[3], 8);
    assert_eq!(find_tooltip(cx, &view), None);
    report_scan(cx, &view, &store, Err(Error::new(ErrorKind::MissingObject)));
    assert_eq!(find_status(cx, &view), QuickSearchStatus::Failed);
    let tooltip = find_tooltip(cx, &view).expect("the label should be explained");
    assert!(tooltip.contains("partial clone"), "{tooltip}");
    assert_eq!(
        indexed_dimmed_rows(cx, &view, 0..12),
        [0, 1, 2, 4, 5, 6, 7],
        "the rows before the failure keep their answers"
    );

    type_query(cx, "x");
    assert_eq!(find_status(cx, &view), QuickSearchStatus::Searching);
    assert_eq!(find_tooltip(cx, &view), None, "it was about another query");
}

/// The loaded page would answer for a few commits only.
#[gpui::test]
fn changed_lines_wait_for_the_index(cx: &mut gpui::TestAppContext) {
    let mut repo = find_fixture_repo(find_fixture_commits());
    let snapshot = HistorySnapshot("history-find-building".into());
    repo.history_state.log_snapshot = Some(snapshot.clone());
    repo.history_state.indexed.requested = Some(snapshot);
    repo.history_state.indexed.epoch = repo.load_epoch;
    repo.history_state.indexed.loading = true;
    let (view, store, cx) = mount_find_fixture(cx, repo);
    open_find_with_shortcut(cx, &view);
    click(cx, CHANGED_LINES);
    type_query(cx, "fix");
    assert_eq!(find_status(cx, &view), QuickSearchStatus::Searching);

    let mut state = (*store.snapshot()).clone();
    state.repos[0].history_state.indexed.loading = false;
    state.repos[0].history_state.indexed.error = Some("index failed".into());
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, &view);
    draw_and_park(cx);
    assert_eq!(find_status(cx, &view), QuickSearchStatus::Failed);
    assert_eq!(find_matches(cx, &view), [0; 0]);

    click(cx, CHANGED_LINES);
    assert_eq!(find_matches(cx, &view), [0, 2, 4]);
}

/// Another mode, focus or author keeps the old page on screen while its log
/// loads, without a snapshot and with the last index's error.
#[gpui::test]
fn changed_lines_wait_for_another_history_to_load(cx: &mut gpui::TestAppContext) {
    let mut repo = find_fixture_repo(find_fixture_commits());
    repo.history_state.indexed.error = Some("index failed".into());
    let (view, store, cx) = mount_find_fixture(cx, repo);
    open_find_with_shortcut(cx, &view);
    click(cx, CHANGED_LINES);
    type_query(cx, "fix");
    assert_eq!(find_status(cx, &view), QuickSearchStatus::Failed);

    let show = |cx: &mut gpui::VisualTestContext, change: fn(&mut RepoState)| {
        let mut state = (*store.snapshot()).clone();
        change(&mut state.repos[0]);
        store.replace_snapshot_for_test(Arc::new(state));
        sync_view_with_store(cx, &view);
        draw_and_park(cx);
        find_status(cx, &view)
    };
    let loading = show(cx, |repo| {
        let Loadable::Ready(page) = &repo.history_state.log else {
            panic!("the fixture has a page");
        };
        repo.history_state.retained_log_while_loading = Some(Arc::clone(page));
        repo.history_state.log = Loadable::Loading;
        repo.history_state.log_rev += 1;
    });
    assert_eq!(loading, QuickSearchStatus::Searching);
    let loaded = show(cx, |repo| {
        let page = repo
            .history_state
            .retained_log_while_loading
            .take()
            .unwrap();
        repo.history_state.log = Loadable::Ready(page);
        repo.history_state.log_rev += 1;
        repo.history_state.log_snapshot = Some(HistorySnapshot("another".into()));
    });
    assert_eq!(
        loaded,
        QuickSearchStatus::Searching,
        "the error is the last index's"
    );
}

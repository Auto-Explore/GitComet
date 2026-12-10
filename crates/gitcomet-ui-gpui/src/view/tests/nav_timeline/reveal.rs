use super::*;
use gitcomet_core::domain::{Commit, LogPage};
use gitcomet_state::model::PendingLogLoad;

#[gpui::test]
fn a_cross_repo_reveal_of_a_loaded_commit_is_one_visit(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, REVIEW);
    let origin = assert_review(&view, cx, 1, REVIEW, Live);

    let reference = CommitId("abc1234567890123456789012345678901234567".into());
    let store = ready_store(&view, cx, 1);
    let mut state = (*store.snapshot()).clone();
    let repo = &mut state.repos[1];
    repo.history_state.log = Loadable::Ready(Arc::new(LogPage {
        commits: vec![Commit {
            id: reference.clone(),
            parent_ids: Default::default(),
            summary: "In the loaded page".into(),
            author: "Test".into(),
            time: std::time::SystemTime::UNIX_EPOCH,
        }],
        next_cursor: None,
    }));
    let refresh = PendingLogLoad {
        walk: repo.history_walk(),
        author: None,
        focus: Default::default(),
        limit: 1,
        cursor: None,
    };
    repo.loads_in_flight.request_log(refresh).unwrap();
    store.replace_snapshot_for_test(Arc::new(state));
    settle(&view, cx);

    let (host, target) = host_and_repository(&view, cx, 2);
    cx.update(|_, app| host.reveal_commit(&target, &reference, app).unwrap());
    settle(&view, cx);
    let landing = assert_history(&view, cx, 2, Some(reference.as_ref()));
    step(&view, cx, false);
    assert_eq!(assert_review(&view, cx, 1, REVIEW, Live), origin);
    step(&view, cx, true);
    assert_eq!(
        assert_history(&view, cx, 2, Some(reference.as_ref())),
        landing
    );
}

#[gpui::test]
fn input_at_the_activated_repo_supersedes_its_deferred_reveal(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    let store = ready_store(&view, cx, 1);
    let (_, target) = host_and_repository(&view, cx, 2);
    let (parked, input_epoch) = cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.reveal_repository_commit(&target, CommitId("abc1234".into()), window, cx);
            reduced(&store);
            let previous = Arc::clone(&root.state);
            root.apply_state_snapshot(store.snapshot(), cx);
            root.observe_published_place(&previous, window, cx);
            let timeline = &root.repositories.navigation.timeline;
            assert_eq!(timeline.current().unwrap().repo.0, target.repo_id());
            assert!(timeline.pending().is_none());

            let parked = store.pause_worker_for_test();
            store.dispatch(activate(2));
            (parked, store.navigation_input_epoch())
        })
    });
    cx.run_until_parked();
    assert_eq!(store.navigation_input_epoch(), input_epoch);
    drop(parked);
    settle(&view, cx);

    assert_history(&view, cx, 2, None);
}

use super::super::worktree_row_tests::{draw, worktree_fixture};
use crate::view::test_support;
use crate::view::*;
use gitcomet_core::worktree_merge::WorktreeMergeState;
use std::time::{Duration, SystemTime};

fn timer_running(cx: &mut gpui::VisualTestContext, view: &Entity<GitCometView>) -> bool {
    cx.update(|_, app| {
        view.read(app)
            .sidebar_pane
            .read(app)
            .relative_time_repaint
            .task
            .is_some()
    })
}

#[gpui::test]
fn relative_times_repaint_each_minute_while_shown(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let an_hour_ago = SystemTime::now() - Duration::from_secs(3600);
    let (view, cx, _) = draw(cx, worktree_fixture(Some(an_hour_ago), None));
    for _ in 0..2 {
        assert!(test_support::sidebar_repaints_after_a_minute(cx, &view));
    }

    let quiet = worktree_fixture(None, None);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, quiet, cx)
        });
        let pane = view.read(app).sidebar_pane.clone();
        pane.update(app, |_, cx| cx.notify());
    });
    test_support::redraw(cx);
    // The first tick still answers the last frame that drew a time.
    test_support::sidebar_repaints_after_a_minute(cx, &view);
    assert!(!test_support::sidebar_repaints_after_a_minute(cx, &view));
    assert!(
        !timer_running(cx, &view),
        "the timer stops once no time is drawn"
    );
    assert!(!test_support::sidebar_repaints_after_a_minute(cx, &view));
}

#[gpui::test]
fn a_sidebar_without_times_starts_no_timer(cx: &mut gpui::TestAppContext) {
    let (view, cx, _) = draw(
        cx,
        worktree_fixture(None, Some(WorktreeMergeState::NotMerged)),
    );
    assert!(!timer_running(cx, &view));
}

#[gpui::test]
fn a_tag_age_keeps_the_timer_running(cx: &mut gpui::TestAppContext) {
    let mut state = worktree_fixture(None, None);
    Arc::make_mut(&mut state).repos[0].tags =
        Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
            name: "v1".into(),
            target: CommitId("a".into()),
            created: Some(SystemTime::now() - Duration::from_secs(600)),
        }]));
    let (view, cx, _) = draw(cx, state);
    assert!(timer_running(cx, &view));
}

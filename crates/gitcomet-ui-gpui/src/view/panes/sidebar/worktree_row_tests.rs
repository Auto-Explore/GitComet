use super::*;
use crate::view::test_support::{self, TestBackend};
use gitcomet_core::domain::Worktree;
use gitcomet_core::worktree_merge::{WorktreeMergeState, WorktreeMergeUnknown};
use rustc_hash::FxHashMap;
use std::time::{Duration, SystemTime};

const LINKED: &str = "/tmp/gitcomet-long-sidebar-linked";

pub(super) fn worktree_fixture(
    last_activity: Option<SystemTime>,
    merge: Option<WorktreeMergeState>,
) -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(1);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
        path: PathBuf::from(LINKED),
        bare: false,
        head: Some(CommitId("b".into())),
        branch: Some("topic".into()),
        detached: false,
        last_activity,
    }]));
    repo.worktrees_rev += 1;
    with_merge(&mut state, merge);
    state
}

fn with_merge(state: &mut Arc<AppState>, merge: Option<WorktreeMergeState>) {
    let repo = &mut Arc::make_mut(state).repos[0];
    repo.worktree_merge = Loadable::Ready(Arc::new(
        merge
            .map(|merge| FxHashMap::from_iter([(PathBuf::from(LINKED), merge)]))
            .unwrap_or_default(),
    ));
    repo.worktree_merge_rev += 1;
}

pub(super) fn draw(
    cx: &mut gpui::TestAppContext,
    state: Arc<AppState>,
) -> (
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    usize,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    test_support::redraw(cx);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    let ix = cx.update(|_, app| {
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .iter()
                .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
                .expect("a worktree row")
        })
    });
    (view, cx, ix)
}

fn merge_word(cx: &mut gpui::VisualTestContext, ix: usize) -> Option<gpui::Bounds<Pixels>> {
    cx.debug_bounds(format!("worktree_merge_{ix}").leak())
}

fn sidebar_renders(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) -> usize {
    cx.update(|_, app| view.read(app).sidebar_pane.read(app).render_count)
}

#[gpui::test]
fn the_merge_state_follows_the_time_on_the_second_line(cx: &mut gpui::TestAppContext) {
    let an_hour_ago = SystemTime::now() - Duration::from_secs(3600);
    let (_view, cx, ix) = draw(
        cx,
        worktree_fixture(Some(an_hour_ago), Some(WorktreeMergeState::NotMerged)),
    );
    let detail_line = cx
        .debug_bounds(format!("worktree_detail_{ix}").leak())
        .unwrap();
    let time = cx
        .debug_bounds(format!("worktree_activity_{ix}").leak())
        .unwrap();
    let merge = merge_word(cx, ix).expect("the merge state on the second line");
    assert!(merge.size.width > px(0.0));
    assert!(time.right() <= merge.left());
    assert!(detail_line.top() <= merge.top() && merge.bottom() <= detail_line.bottom());
}

#[gpui::test]
fn the_base_and_an_unknown_state_show_no_word(cx: &mut gpui::TestAppContext) {
    for merge in [
        None,
        Some(WorktreeMergeState::Base),
        Some(WorktreeMergeState::Unknown(WorktreeMergeUnknown::GitFailed)),
    ] {
        let (_view, cx, ix) = draw(cx, worktree_fixture(None, merge.clone()));
        assert!(merge_word(cx, ix).is_none(), "{merge:?}");
    }
}

#[gpui::test]
fn the_merge_word_says_where_the_worktree_was_merged(cx: &mut gpui::TestAppContext) {
    let merged = WorktreeMergeState::MergedViaMergeCommit {
        into: "origin/main".into(),
    };
    let (view, cx, ix) = draw(cx, worktree_fixture(None, Some(merged)));
    let word = merge_word(cx, ix).unwrap();
    cx.simulate_mouse_move(word.center(), None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        test_support::tooltip_text(cx, &view),
        Some("Merged into origin/main by a merge commit.".into())
    );
}

#[gpui::test]
fn a_merge_load_landing_alone_repaints_the_worktree_row(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let mut state = worktree_fixture(None, None);
    let (view, cx, ix) = draw(cx, state.clone());
    assert!(merge_word(cx, ix).is_none());
    let before = sidebar_renders(cx, &view);

    let mut unannounced = state.clone();
    Arc::make_mut(&mut unannounced).repos[0].worktree_merge = Loadable::Ready(Arc::new(
        FxHashMap::from_iter([(PathBuf::from(LINKED), WorktreeMergeState::NotMerged)]),
    ));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, unannounced, cx)
        })
    });
    assert_eq!(
        sidebar_renders(cx, &view),
        before,
        "the revision, not the data, wakes the pane"
    );

    with_merge(&mut state, Some(WorktreeMergeState::NotMerged));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        })
    });
    assert!(sidebar_renders(cx, &view) > before);
    assert!(merge_word(cx, ix).is_some(), "the landed state is drawn");
}

#[gpui::test]
fn line_two_keeps_some_path_however_crowded(cx: &mut gpui::TestAppContext) {
    let an_hour_ago = SystemTime::now() - Duration::from_secs(3600);
    let (view, cx, ix) = draw(
        cx,
        worktree_fixture(Some(an_hour_ago), Some(WorktreeMergeState::NothingToMerge)),
    );
    let roomy = merge_word(cx, ix).expect("the word fits a wide sidebar");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_sidebar_width_from_pixels(px(170.0));
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let path = cx
        .debug_bounds(format!("worktree_path_detail_{ix}").leak())
        .unwrap();
    assert!(path.size.width >= px(56.0), "path {path:?}");
    let crowded = merge_word(cx, ix).map_or(px(0.0), |word| word.size.width);
    assert!(
        crowded < roomy.size.width,
        "the word gives way: {crowded:?}"
    );
}

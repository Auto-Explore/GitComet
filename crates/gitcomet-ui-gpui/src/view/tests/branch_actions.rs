use super::*;
use crate::view::branch_actions::LOCAL_BRANCH_COMPARISONS;

#[gpui::test]
fn command_decisions_resolve_only_the_branch_they_need(cx: &mut gpui::TestAppContext) {
    const COUNT: usize = 10_000;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = view_state_with_active_ready_repo(RepoId(1));
    state.git_runtime = available_git_runtime_state();
    let repo = &mut state.repos[0];
    let last = format!("branch-{}", COUNT - 1);
    repo.head_branch = Loadable::Ready(last);
    repo.branches = Loadable::Ready(Arc::new(
        (0..COUNT)
            .map(|ix| Branch {
                name: format!("branch-{ix}"),
                target: CommitId("deadbeef".into()),
                upstream: (ix + 1 == COUNT).then(|| Upstream {
                    remote: "origin".into(),
                    branch: "main".into(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .collect(),
    ));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "origin".into(),
        name: "main".into(),
        target: CommitId("beef".into()),
    }]));
    repo.branches_rev += 1;
    repo.remote_branches_rev += 1;
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            let _ = LOCAL_BRANCH_COMPARISONS.take();
            let palette = this.command_palette_context(cx);
            let full = LOCAL_BRANCH_COMPARISONS.take();
            assert_eq!(palette.pull_unavailable, None);
            assert_eq!(palette.push_unavailable, None);
            assert_eq!(palette.push_with_tags_unavailable, [None; 2]);
            let collapsed = this.sidebar_collapsed;
            this.execute_command("toggle-sidebar", Some(window), cx);
            assert_ne!(this.sidebar_collapsed, collapsed);
            let unrelated = LOCAL_BRANCH_COMPARISONS.take();
            assert_eq!((full, unrelated), (COUNT, 0));
        });
    });
}

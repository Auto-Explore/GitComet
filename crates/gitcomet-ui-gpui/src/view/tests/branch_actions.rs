use super::*;
use crate::view::branch_actions::LOCAL_BRANCH_COMPARISONS;
use gitcomet_ui_kit::test_support::TestWindows as _;

#[gpui::test]
fn command_decisions_resolve_only_the_branch_they_need(cx: &mut gpui::TestAppContext) {
    const COUNT: usize = 10_000;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.open_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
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
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    }]));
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

#[test]
fn tag_actions_need_the_configured_remote_but_allow_a_missing_tracking_ref() {
    use gitcomet_core::tag_push::TagPushMode;
    let upstream = Some(Upstream {
        remote: "publish".into(),
        branch: "new-branch".into(),
    });
    let remote = |name: &str| Remote {
        name: name.into(),
        url: None,
        default_branch: None,
    };
    let mut repo = repo_with_push_state(upstream, Loadable::Loading);
    repo.remote_branches = Loadable::Ready(Arc::new(vec![]));
    for remotes in [
        Loadable::Loading,
        Loadable::Ready(Arc::new(vec![])),
        Loadable::Ready(Arc::new(vec![remote("origin")])),
    ] {
        repo.remotes = remotes;
        let actions = BranchActions::new(&repo, &Default::default());
        assert_eq!(actions.push(), PushRequest::Push);
        assert!(actions.tag_push_unavailable().is_some());
        for mode in TagPushMode::ALL {
            assert!(actions.tag_request(mode).is_none());
        }
    }

    repo.remotes = Loadable::Ready(Arc::new(vec![remote("publish")]));
    let actions = BranchActions::new(&repo, &Default::default());
    assert!(!actions.has_live_upstream());
    assert_eq!(actions.tag_push_unavailable(), None);
    for mode in TagPushMode::ALL {
        let request = actions.tag_request(mode).unwrap();
        assert_eq!(request.remote, "publish");
        assert_eq!(request.branch, "new-branch");
        assert!(!request.set_upstream);
    }
}

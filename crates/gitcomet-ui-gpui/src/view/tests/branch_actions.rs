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
fn default_branch_push_warning_follows_git_push_and_excludes_annex_takeover() {
    let mut repo = repo_with_push_state(
        Some(Upstream {
            remote: "fork".into(),
            branch: "trunk".into(),
        }),
        Loadable::Ready(Arc::new(vec![Remote {
            name: "fork".into(),
            url: None,
            default_branch: Some("trunk".into()),
        }])),
    );
    let settings = gitcomet_state::model::LargeFileSettings::default();
    let warning = |repo: &RepoState, settings: &gitcomet_state::model::LargeFileSettings| {
        BranchActions::new(repo, settings).default_branch_push_warning()
    };
    assert!(warning(&repo, &settings).is_some());
    repo.head_branch = Loadable::Ready("HEAD".into());
    assert!(warning(&repo, &settings).is_none());
    let adjusted = "adjusted/topic(unlocked)";
    repo.head_branch = Loadable::Ready(adjusted.into());
    if let Loadable::Ready(branches) = &mut repo.branches {
        Arc::make_mut(branches)[0].name = adjusted.into();
    }
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.uuid = Some("u".into());
    repo.large_file_support = Loadable::Ready(Arc::new(support));
    assert!(warning(&repo, &settings).is_none());
    assert!(
        BranchActions::new(&repo, &settings)
            .tag_push_unavailable()
            .is_some_and(|reason| reason.contains("git-annex"))
    );
    let git = gitcomet_state::model::LargeFileSettings {
        annex_pull_push: false,
        ..settings
    };
    assert!(warning(&repo, &git).is_some());
    assert_eq!(BranchActions::new(&repo, &git).tag_push_unavailable(), None);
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

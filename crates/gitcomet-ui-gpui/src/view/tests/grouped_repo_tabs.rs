use super::*;
use gitcomet_state::model::RepositoryKey;
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;

fn checkout(id: u64, folder: &str, branch: &str, project: &str) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(id),
        RepoSpec {
            workdir: folder.into(),
        },
    );
    repo.common_dir = Some(Arc::from(Path::new(project).join(".git")));
    repo.is_linked_worktree = folder != project;
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready(branch.into());
    repo
}

fn interleaved() -> AppState {
    AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![
            checkout(1, "/work/project", "dev", "/work/project"),
            checkout(2, "/other/project", "dev", "/other/project"),
            checkout(3, "/work/feature", "feat/header", "/work/project"),
        ],
        ..AppState::test_default()
    }
}

#[derive(Default)]
struct LocationBackend {
    requests: Mutex<Vec<PathBuf>>,
    branch_requests: Mutex<Vec<PathBuf>>,
}

impl GitBackend for LocationBackend {
    fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        panic!("location lookup must leave the repository unloaded")
    }

    fn repository_location(
        &self,
        workdir: &Path,
    ) -> Result<gitcomet_core::services::RepositoryLocation> {
        self.requests.lock().unwrap().push(workdir.into());
        Ok(gitcomet_core::services::RepositoryLocation {
            common_dir: Some(if workdir == Path::new("/work/feature") {
                "/work/project/.git".into()
            } else {
                workdir.join(".git")
            }),
            linked: workdir == Path::new("/work/feature"),
        })
    }

    fn repository_tab_location(
        &self,
        workdir: &Path,
    ) -> Result<(gitcomet_core::services::RepositoryLocation, Option<String>)> {
        self.branch_requests.lock().unwrap().push(workdir.into());
        Ok((
            gitcomet_core::services::RepositoryLocation {
                common_dir: Some("/work/project/.git".into()),
                linked: true,
            },
            Some("topic/restore".into()),
        ))
    }
}

#[gpui::test]
fn restored_repo_tab_refreshes_stale_identity_without_an_alias_or_activation(
    cx: &mut gpui::TestAppContext,
) {
    let backend = Arc::new(LocationBackend::default());
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::saved(
            &RepositorySettingsTarget {
                key: RepositoryKey::CommonDir("/old/project/.git".into()),
                workdir: "/work/feature".into(),
                linked: true,
                custom_name: None,
            },
            app,
        );
        repository_names::initialize(false, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    for repo in &mut state.repos[1..] {
        repo.common_dir = None;
        repo.open = Loadable::NotLoaded;
        repo.head_branch = Loadable::NotLoaded;
    }
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    pump_until(cx, "refreshed tab locations", |_| {
        store.snapshot().repo_tab_order() == [1, 3, 2].map(RepoId)
    });
    sync_view_snapshot(cx, &view);
    pump_until(cx, "restored tab branch", |_| {
        store.snapshot().repos[2].restored_tab_branch.is_some()
    });
    let state = store.snapshot();
    assert_eq!(state.repos[2].open, Loadable::NotLoaded);
    assert_eq!(
        state.repos[2].restored_tab_branch.as_deref(),
        Some("topic/restore")
    );
    assert_eq!(state.active_repo, Some(RepoId(1)));
    sync_view_snapshot(cx, &view);
    cx.run_until_parked();
    assert_eq!(
        *backend.requests.lock().unwrap(),
        [
            PathBuf::from("/other/project"),
            PathBuf::from("/work/feature")
        ]
    );
    assert_eq!(
        *backend.branch_requests.lock().unwrap(),
        [PathBuf::from("/work/feature")]
    );
}

fn publish_tabs(view: &Entity<GitCometView>, state: AppState, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, Arc::new(state), cx)
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

#[gpui::test]
fn grouped_repo_tabs_fold_around_the_active_checkout_and_split_on_close(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = interleaved();
    publish_tabs(&view, state.clone(), cx);
    let bounds = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        cx.debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let header = bounds(cx, "repo_tab_group_1");
    assert!(header.right() <= bounds(cx, "repo_tab_1").left());
    assert!(bounds(cx, "repo_tab_1").right() <= bounds(cx, "repo_tab_3").left());
    assert!(bounds(cx, "repo_tab_3").right() <= bounds(cx, "repo_tab_2").left());
    assert!(cx.debug_bounds("repo_tab_group_2").is_none());
    cx.simulate_click(header.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_1").is_some());
    assert!(cx.debug_bounds("repo_tab_3").is_none());
    assert!(cx.debug_bounds("repo_tab_group_count_1").is_some());
    state.active_repo = Some(RepoId(3));
    publish_tabs(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_1").is_none());
    assert!(cx.debug_bounds("repo_tab_3").is_some());
    state.active_repo = Some(RepoId(2));
    publish_tabs(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_1").is_none());
    assert!(cx.debug_bounds("repo_tab_3").is_none());
    assert!(cx.debug_bounds("repo_tab_group_1").is_some());
    let grouped = state.clone();
    state.repos.remove(0);
    publish_tabs(&view, state, cx);
    assert!(cx.debug_bounds("repo_tab_group_3").is_none());
    assert!(cx.debug_bounds("repo_tab_3").is_some());
    publish_tabs(&view, grouped, cx);
    assert!(cx.debug_bounds("repo_tab_1").is_some());
    assert!(cx.debug_bounds("repo_tab_3").is_some());
}

fn drag_tab(
    cx: &mut gpui::VisualTestContext,
    source: &'static str,
    target: &'static str,
    fraction: f32,
) {
    let start = cx.debug_bounds(source).expect("drag source").center();
    let bounds = cx.debug_bounds(target).expect("drag target");
    let end = gpui::point(
        bounds.left() + bounds.size.width * fraction,
        bounds.center().y,
    );
    let modifiers = gpui::Modifiers::default();
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_move(start, None, modifiers);
    cx.simulate_mouse_down(start, left, modifiers);
    let step = if start.x < end.x { px(10.0) } else { px(-10.0) };
    cx.simulate_mouse_move(gpui::point(start.x + step, start.y), Some(left), modifiers);
    cx.simulate_mouse_move(end, Some(left), modifiers);
    cx.simulate_mouse_up(end, left, modifiers);
    cx.run_until_parked();
}

#[gpui::test]
fn dragging_grouped_repo_tabs_moves_siblings_and_whole_groups(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    store.replace_snapshot_for_test(Arc::new(interleaved()));
    sync_view_snapshot(cx, &view);
    let expect_order = |cx: &mut gpui::VisualTestContext, order: [u64; 3]| {
        store.barrier_for_test().recv().unwrap();
        let state = store.snapshot();
        assert_eq!(
            state.repos.iter().map(|repo| repo.id).collect::<Vec<_>>(),
            order.map(RepoId)
        );
        assert_eq!(state.active_repo, Some(RepoId(1)));
        sync_view_snapshot(cx, &view);
    };
    drag_tab(cx, "repo_tab_group_1", "repo_tab_2", 0.9);
    expect_order(cx, [2, 1, 3]);
    drag_tab(cx, "repo_tab_3", "repo_tab_1", 0.1);
    expect_order(cx, [2, 3, 1]);
    drag_tab(cx, "repo_tab_3", "repo_tab_2", 0.1);
    expect_order(cx, [2, 3, 1]);
    drag_tab(cx, "repo_tab_2", "repo_tab_1", 0.9);
    expect_order(cx, [3, 1, 2]);
}

#[gpui::test]
fn oversized_repo_tab_group_keeps_its_header_and_reveals_the_active_checkout(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = AppState::test_default();
    for ix in 1..=24 {
        state.repos.push(checkout(
            ix,
            &format!("/work/tree-{ix}"),
            &format!("feat/{ix}"),
            "/work/project",
        ));
    }
    state.active_repo = Some(RepoId(24));
    publish_tabs(&view, state.clone(), cx);
    let viewport = cx.update(|_, app| test_support::repo_tab_strip_viewport(view.read(app), app));
    let visible = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let header = cx.debug_bounds("repo_tab_group_1").unwrap();
        let tab = cx.debug_bounds(selector).unwrap();
        assert!(
            (header.left() - viewport.left()).abs() <= px(1.0),
            "pinned header {header:?} in {viewport:?}"
        );
        assert!(
            tab.left() >= header.right() && tab.right() <= viewport.right() + px(1.0),
            "active {tab:?}, header {header:?}, viewport {viewport:?}"
        );
    };
    test_support::redraw(cx);
    test_support::redraw(cx);
    visible(cx, "repo_tab_24");
    state.active_repo = Some(RepoId(7));
    publish_tabs(&view, state.clone(), cx);
    test_support::redraw(cx);
    test_support::redraw(cx);
    visible(cx, "repo_tab_7");
    state.active_repo = Some(RepoId(1));
    publish_tabs(&view, state, cx);
    test_support::redraw(cx);
    test_support::redraw(cx);
    visible(cx, "repo_tab_1");
    let header = cx.debug_bounds("repo_tab_group_1").unwrap();
    cx.simulate_click(header.center(), gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_group_count_1").is_some());
    assert!(cx.debug_bounds("repo_tab_24").is_none());
    assert_eq!(
        cx.update(|_, app| test_support::repo_tab_scroll(view.read(app), app)),
        (px(0.0), px(0.0))
    );
}

#[gpui::test]
fn folding_a_distant_repo_tab_group_keeps_the_manual_scroll_position(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut state = AppState::test_default();
    for ix in 1..=16 {
        let path = format!("/work/project-{ix}");
        state.repos.push(checkout(ix, &path, "main", &path));
    }
    state
        .repos
        .push(checkout(17, "/work/feature", "feature", "/work/project-16"));
    state.active_repo = Some(RepoId(1));
    publish_tabs(&view, state, cx);
    test_support::redraw(cx);
    let viewport = cx.update(|_, app| test_support::repo_tab_strip_viewport(view.read(app), app));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-5000.0))),
        ..Default::default()
    });
    test_support::redraw(cx);
    let header = cx.debug_bounds("repo_tab_group_16").unwrap();
    assert!(viewport.contains(&header.center()));
    cx.simulate_click(header.center(), gpui::Modifiers::default());
    for _ in 0..4 {
        test_support::redraw(cx);
    }
    assert!(cx.debug_bounds("repo_tab_group_count_16").is_some());
    let folded = cx.debug_bounds("repo_tab_group_16").unwrap();
    assert!(
        viewport.contains(&folded.center()),
        "header {folded:?} in {viewport:?}"
    );
    let (scroll, _) = cx.update(|_, app| test_support::repo_tab_scroll(view.read(app), app));
    assert!(scroll > px(0.0));
}

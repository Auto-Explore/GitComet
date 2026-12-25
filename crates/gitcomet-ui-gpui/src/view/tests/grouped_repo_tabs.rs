use super::*;
use gitcomet_state::model::RepositoryKey;
use gitcomet_state::store::repository_settings::RepositorySettingsTarget;

mod submodules;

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
    unavailable: Option<PathBuf>,
    requests: Mutex<Vec<PathBuf>>,
    branch_requests: Mutex<Vec<PathBuf>>,
    gitlinks: Mutex<Vec<PathBuf>>,
    ancestry_requests: Mutex<Vec<PathBuf>>,
}

impl GitBackend for LocationBackend {
    fn open(&self, _workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        panic!("location lookup must leave the repository unloaded")
    }

    fn repository_superprojects(&self, workdir: &Path) -> Result<Vec<PathBuf>> {
        self.ancestry_requests.lock().unwrap().push(workdir.into());
        let links = self.gitlinks.lock().unwrap();
        Ok(workdir
            .ancestors()
            .take_while(|path| links.iter().any(|link| link == path))
            .filter_map(|path| path.parent().map(Path::to_owned))
            .collect())
    }

    fn repository_location(
        &self,
        workdir: &Path,
    ) -> Result<gitcomet_core::services::RepositoryLocation> {
        self.requests.lock().unwrap().push(workdir.into());
        if self.unavailable.as_deref() == Some(workdir) {
            return Err(Error::new(ErrorKind::Unsupported("unavailable settings")));
        }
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
fn a_flat_restored_submodule_gets_its_badge_without_opening_its_parent(
    cx: &mut gpui::TestAppContext,
) {
    let child = "/work/feature/syntax_test";
    let backend = Arc::new(LocationBackend::default());
    backend.gitlinks.lock().unwrap().push(child.into());
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::initialize(false, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut repo = checkout(4, child, "HEAD", child);
    repo.open = Loadable::NotLoaded;
    repo.common_dir = None;
    repo.head_branch = Loadable::NotLoaded;
    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(RepoId(4)),
        repo_tab_mode: gitcomet_state::model::RepoTabMode::Flat,
        ..AppState::test_default()
    }));
    sync_view_snapshot(cx, &view);
    pump_until(cx, "submodule badge", |cx| {
        sync_view_snapshot(cx, &view);
        cx.debug_bounds("submodule_badge_ST").is_some()
    });
    assert_eq!(
        cx.debug_bounds("submodule_badge_ST"),
        cx.debug_bounds("repo_tab_initials_4")
    );
    assert_eq!(store.snapshot().repos[0].open, Loadable::NotLoaded);
    assert!(backend.requests.lock().unwrap().is_empty());
    assert!(backend.branch_requests.lock().unwrap().is_empty());
}

#[gpui::test]
fn home_refreshes_recent_and_pinned_submodule_badges_without_custom_names(
    cx: &mut gpui::TestAppContext,
) {
    let root = Path::new("/work/developer/repositories/a-repo-with-a-long-common-path/trees");
    let child = root.join("feature/fixtures/syntax_test");
    let pin = root.join("project/fixtures/ui-kit");
    let backend = Arc::new(LocationBackend::default());
    backend
        .gitlinks
        .lock()
        .unwrap()
        .extend([child.clone(), pin.clone()]);
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::initialize(false, app);
    });
    let (view, cx) = home_view_with(cx, vec![], vec![child.clone()]);
    let home = cx.update(|_, app| view.read(app).home.clone());
    let refresh = |cx: &mut gpui::VisualTestContext| {
        home.update(cx, |home, cx| {
            home.set_active(false, cx);
            home.pinned_repos = vec![pin.clone()];
            home.set_active(true, cx);
            cx.notify();
        });
    };
    refresh(cx);
    pump_until(cx, "both closed submodules", |cx| {
        cx.debug_bounds("submodule_badge_ST").is_some()
            && cx.debug_bounds("submodule_badge_UK").is_some()
    });
    for (selector, path) in [("submodule_badge_UK", &pin), ("submodule_badge_ST", &child)] {
        let badge = cx.debug_bounds(selector).unwrap().center();
        let detail = badge + gpui::point(px(100.), px(8.));
        cx.simulate_mouse_move(detail, None, gpui::Modifiers::default());
        test_support::wait_for_native_tooltip(cx);
        assert_eq!(
            test_support::tooltip_text(cx, &view),
            Some(path_display::home_relative_display(path))
        );
    }
    backend.gitlinks.lock().unwrap().pop();
    refresh(cx);
    pump_until(cx, "the former submodule returns to a square", |cx| {
        cx.debug_bounds("submodule_badge_UK").is_none()
    });
    assert!(cx.debug_bounds("submodule_badge_ST").is_some());
    assert!(backend.requests.lock().unwrap().is_empty());
}

#[gpui::test]
fn parent_refreshes_share_pending_submodule_reads_across_lists_and_windows(
    cx: &mut gpui::TestAppContext,
) {
    let child = "/work/feature/syntax_test";
    let backend = Arc::new(LocationBackend::default());
    backend.gitlinks.lock().unwrap().push(child.into());
    let stores = [
        AppStore::new_test(Arc::new(TestBackend)),
        AppStore::new_test(Arc::new(TestBackend)),
    ]
    .map(|(store, events)| (Arc::new(store), events));
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::initialize(false, app);
        repository_names::refresh_names(std::iter::once(&PathBuf::from(child)), app);
        for (store, _) in &stores {
            let mut state = interleaved();
            state.repos.push(checkout(4, child, "HEAD", child));
            store.replace_snapshot_for_test(Arc::new(state.clone()));
            repository_names::lookup_tabs(None, &state, store, app);
            for _ in 0..5 {
                let old = state.clone();
                state.repos[2].staged_status_rev += 1;
                repository_names::lookup_tabs(Some(&old), &state, store, app);
            }
        }
    });
    cx.run_until_parked();
    for (store, _) in stores {
        store
            .barrier_for_test()
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        assert!(store.snapshot().repos[3].is_submodule());
    }
    let requests = backend.ancestry_requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|path| path.as_path() == Path::new(child))
            .count(),
        1
    );
}

#[gpui::test]
fn submodule_badges_refresh_when_the_parent_gitlink_changes(cx: &mut gpui::TestAppContext) {
    let child = "/work/feature/syntax_test";
    let backend = Arc::new(LocationBackend::default());
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::initialize(false, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.repos.push(checkout(4, child, "HEAD", child));
    store.replace_snapshot_for_test(Arc::new(state));
    let mut check = |listed: bool, update: fn(&mut RepoState)| {
        *backend.gitlinks.lock().unwrap() = if listed {
            vec![child.into()]
        } else {
            Vec::new()
        };
        let mut state = (*store.snapshot()).clone();
        update(&mut state.repos[2]);
        store.replace_snapshot_for_test(Arc::new(state));
        sync_view_snapshot(cx, &view);
        pump_until(cx, "refreshed tab and repository list badges", |cx| {
            let names = cx.update(|_, app| repository_names::RepositoryNames::snapshot(app));
            names.is_submodule(Path::new(child)) == listed
                && store.snapshot().repos[3].is_submodule() == listed
        });
        sync_view_snapshot(cx, &view);
        assert_eq!(cx.debug_bounds("submodule_badge_ST").is_some(), listed);
        assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    };
    check(true, |_| {});
    check(false, |parent| parent.staged_status_rev += 1);
    check(true, |parent| parent.submodules_rev += 1);
    check(false, |parent| {
        parent.head_branch = Loadable::Ready("other".into());
        parent.head_branch_rev += 1;
    });
    check(true, |parent| {
        parent.detached_head_commit = Some(CommitId("123abc".into()))
    });
}

#[gpui::test]
fn restored_tabs_reuse_the_swept_location_for_names(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::HeadTracking;
    use gitcomet_state::model::{RepoTrackingSnapshot, RepoTrackingState};
    use gitcomet_state::msg::{RepoTabLocation, RepoTabsMsg};

    let backend = Arc::new(LocationBackend::default());
    let (store, _events) = AppStore::new_test(Arc::new(TestBackend));
    let store = Arc::new(store);
    let mut state = interleaved();
    let repo = &mut state.repos[2];
    repo.open = Loadable::NotLoaded;
    repo.head_branch = Loadable::NotLoaded;
    repo.tracking = RepoTrackingState::Current(RepoTrackingSnapshot {
        tracking: HeadTracking::Untracked {
            branch: "topic".into(),
        },
        checked_at: std::time::UNIX_EPOCH,
    });
    let location = RepoTabLocation {
        lifetime: repo.lifetime_id(),
        workdir: repo.spec.workdir.clone(),
        common_dir: repo.common_dir.take(),
        branch: None,
        superprojects: None,
    };
    store.replace_snapshot_for_test(Arc::new(state));
    store.dispatch(Msg::RepoTabs(RepoTabsMsg::Locations(vec![location])));
    store
        .barrier_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
        repository_names::initialize(false, app);
        repository_names::lookup_tabs(None, &store.snapshot(), &store, app);
    });
    cx.run_until_parked();
    let names = cx.update(|app| repository_names::RepositoryNames::snapshot(app));
    let target = names.target(Path::new("/work/feature")).unwrap();
    assert!(target.linked);
    assert_eq!(
        target.key,
        RepositoryKey::CommonDir("/work/project/.git".into())
    );
    assert!(backend.requests.lock().unwrap().is_empty());
    assert!(backend.branch_requests.lock().unwrap().is_empty());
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

fn assert_inactive_mark(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
    lane: Option<crate::view::history_graph::LaneColorIx>,
) {
    use crate::view::lane_colors::{LaneTone, lane_rgba};
    use gitcomet_ui_kit::test_support::{color_close, painted_fills_inside};
    let theme = cx.update(|_, app| AppTheme::current(app));
    let ink = lane.map_or(theme.colors.foreground.primary, |index| {
        lane_rgba(theme, index, LaneTone::Washed)
    });
    let expected = crate::theme::with_alpha(ink, if theme.is_dark { 0.16 } else { 0.11 });
    let fills = painted_fills_inside(cx, selector);
    assert!(
        fills.iter().any(|fill| color_close(*fill, expected)),
        "{selector} expected {expected:?}, got {fills:?}"
    );
}

#[gpui::test]
fn restored_repo_tab_marks_use_the_active_log_palette_before_activation(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::BranchLaneColors;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = interleaved();
    state
        .repos
        .push(checkout(4, "/work/detached", "HEAD", "/work/project"));
    for repo in &mut state.repos[2..] {
        repo.open = Loadable::NotLoaded;
        repo.head_branch = Loadable::NotLoaded;
    }
    state.repos[2].restored_tab_branch = Some("feat/header".into());
    publish_tabs(&view, state.clone(), cx);
    let colors = BranchLaneColors::for_repo(&state.repos[0]);
    assert_inactive_mark(
        cx,
        "repo_tab_initials_3",
        Some(colors.branch("feat/header")),
    );
    assert_inactive_mark(cx, "repo_tab_initials_4", None);

    let head = CommitId("shared-tip".into());
    state.repos[0].worktrees = Loadable::Ready(Arc::new(
        [(0, Some("dev")), (2, Some("feat/header")), (3, None)]
            .into_iter()
            .map(|(index, branch)| Worktree {
                path: state.repos[index].spec.workdir.clone(),
                branch: branch.map(str::to_owned),
                head: Some(head.clone()),
                bare: false,
                detached: branch.is_none(),
                last_activity: None,
                missing: false,
            })
            .collect(),
    ));
    state.repos[0].worktrees_rev += 1;
    let colors = BranchLaneColors::for_repo(&state.repos[0]);
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(
        cx,
        "repo_tab_initials_3",
        Some(colors.branch("feat/header")),
    );
    assert_inactive_mark(cx, "repo_tab_initials_4", Some(colors.detached(&head)));

    state.repos[2].open = Loadable::Ready(());
    state.repos[2].head_branch = Loadable::Ready("new-branch".into());
    state.repos[2].head_branch_rev += 1;
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(cx, "repo_tab_initials_3", Some(colors.branch("new-branch")));

    state.repos[2].head_branch = Loadable::Ready("HEAD".into());
    state.repos[2].head_branch_rev += 1;
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(cx, "repo_tab_initials_3", None);
    state.repos[2].detached_head_commit = Some(head.clone());
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(cx, "repo_tab_initials_3", Some(colors.detached(&head)));

    state.repos[2].set_backend_parked_for_test(true);
    publish_tabs(&view, state, cx);
    assert_inactive_mark(
        cx,
        "repo_tab_initials_3",
        Some(colors.branch("feat/header")),
    );
}

#[gpui::test]
fn inactive_repo_tab_marks_outside_the_selected_group_stay_grey(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = interleaved();
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(cx, "repo_tab_initials_2", None);
    state.active_repo = Some(RepoId(2));
    publish_tabs(&view, state.clone(), cx);
    assert_inactive_mark(cx, "repo_tab_initials_1", None);
    assert_inactive_mark(cx, "repo_tab_initials_3", None);
    state.active_repo = Some(RepoId(1));
    state.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    publish_tabs(&view, state, cx);
    assert_inactive_mark(cx, "repo_tab_initials_3", None);
}

#[gpui::test]
fn repo_tab_groups_match_the_inactive_sidebar_tabs(cx: &mut gpui::TestAppContext) {
    use gitcomet_ui_kit::test_support::{color_close, painted_fills_inside};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut theme = AppTheme::gitcomet_dark();
    let mut sidebar = *theme.colors.sidebar;
    sidebar.background.alpha = 0.5;
    sidebar.tab_track = gpui::rgb(0x223344);
    theme.colors.sidebar = Box::leak(Box::new(sidebar));
    cx.update(|window, app| {
        crate::theme::set_window_theme(app, window.window_handle().window_id(), theme);
    });
    publish_tabs(&view, interleaved(), cx);
    for (selector, color) in [
        ("repo_tab_group_1", sidebar.tab_track),
        ("repo_tab_hover_box_3", sidebar.tab_track),
        ("repo_tab_hover_box_1", theme.colors.surface.chrome),
    ] {
        assert!(
            painted_fills_inside(cx, selector)
                .iter()
                .any(|fill| color_close(*fill, color)),
            "{selector} should use {color:?}"
        );
    }
}

fn activate_with_reduced_motion(cx: &mut gpui::VisualTestContext) {
    cx.update(|window, app| {
        app.set_reduce_motion(true);
        window.activate_window();
    });
    cx.run_until_parked();
    cx.update(|window, _| assert!(window.is_window_active()));
}

#[gpui::test]
fn repo_tab_layout_changes_immediately_when_inactive_or_motion_is_reduced(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.deactivate_window();
    cx.update(|window, app| {
        assert!(!window.is_window_active());
        app.set_reduce_motion(false);
    });
    let mut flat = interleaved();
    flat.repo_tab_mode = gitcomet_state::model::RepoTabMode::Flat;
    publish_tabs(&view, flat.clone(), cx);
    let first = cx.debug_bounds("repo_tab_1").unwrap();
    publish_tabs(&view, interleaved(), cx);
    let header = cx.debug_bounds("repo_tab_group_1").unwrap();
    let primary = cx.debug_bounds("repo_tab_1").unwrap();
    let linked = cx.debug_bounds("repo_tab_3").unwrap();
    let other = cx.debug_bounds("repo_tab_2").unwrap();
    assert!(
        header.right() <= primary.left(),
        "{header:?} overlaps {primary:?}"
    );
    assert!(primary.right() <= linked.left() && linked.right() <= other.left());
    activate_with_reduced_motion(cx);
    publish_tabs(&view, flat, cx);
    assert!(cx.debug_bounds("repo_tab_group_1").is_none());
    assert_eq!(cx.debug_bounds("repo_tab_1"), Some(first));
    assert!(
        cx.debug_bounds("repo_tab_2").unwrap().right()
            <= cx.debug_bounds("repo_tab_3").unwrap().left()
    );
}

#[gpui::test]
fn grouped_repo_tabs_fold_around_the_active_checkout_and_split_on_close(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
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

fn hold_tab_at(
    cx: &mut gpui::VisualTestContext,
    source: &'static str,
    end: gpui::Point<gpui::Pixels>,
) {
    let start = cx.debug_bounds(source).expect("drag source").center();
    let modifiers = gpui::Modifiers::default();
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_move(start, None, modifiers);
    cx.simulate_mouse_down(start, left, modifiers);
    let step = if start.x < end.x { px(10.0) } else { px(-10.0) };
    cx.simulate_mouse_move(gpui::point(start.x + step, start.y), Some(left), modifiers);
    cx.simulate_mouse_move(end, Some(left), modifiers);
}

fn drag_tab(
    cx: &mut gpui::VisualTestContext,
    source: &'static str,
    target: &'static str,
    fraction: f32,
) {
    let bounds = cx.debug_bounds(target).expect("drag target");
    let end = gpui::point(
        bounds.left() + bounds.size.width * fraction,
        bounds.center().y,
    );
    hold_tab_at(cx, source, end);
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn reduced_motion_keeps_a_dragged_repo_tab_group_under_the_pointer(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    activate_with_reduced_motion(cx);
    publish_tabs(&view, interleaved(), cx);
    let header = "repo_tab_group_1";
    let start = cx.debug_bounds(header).unwrap().center();
    let tab = cx.debug_bounds("repo_tab_1").unwrap();
    let end = gpui::point(start.x + px(60.0), start.y);
    hold_tab_at(cx, header, end);
    test_support::redraw(cx);
    let moved = cx.debug_bounds(header).unwrap();
    assert!(moved.contains(&end));
    let shift = moved.center().x - start.x;
    assert!(shift > px(40.0), "group moved only {shift:?}");
    assert_eq!(
        cx.debug_bounds("repo_tab_1").unwrap().left(),
        tab.left() + shift
    );
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
    test_support::redraw(cx);
    assert_eq!(cx.debug_bounds(header).unwrap().center(), start);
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
fn grouped_repo_tabs_leave_room_for_the_whole_branch_before_ellipsizing(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = interleaved();
    let branch = "feature/align-tail-under-window-controls-02";
    state.repos[0].head_branch = Loadable::Ready(branch.into());
    publish_tabs(&view, state, cx);
    let label = cx.debug_bounds("repo_tab_label_1").unwrap();
    let width = cx.update(|window, _| {
        let run = window.text_style().to_run(branch.len());
        window
            .text_system()
            .shape_line(branch.into(), px(13.0), &[run], None)
            .width
    });
    assert!(
        label.size.width >= width.ceil() + px(1.0),
        "{label:?} for {width:?}"
    );
}

#[gpui::test]
fn oversized_repo_tab_group_keeps_its_header_and_reveals_the_active_checkout(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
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
    let workspace_id = cx.update(|window, app| {
        crate::workspaces::initialize_for_test(app, Vec::new());
        crate::workspaces::sync_window(
            app,
            window.window_handle().window_id(),
            None,
            state
                .repos
                .iter()
                .map(|repo| repo.spec.workdir.clone())
                .collect(),
            Some(state.repos[23].spec.workdir.clone()),
        )
        .unwrap()
    });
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
    let original = cx.debug_bounds("repo_tab_group_1").unwrap().size.width;
    for name in ["Long title for a worktree group", ""] {
        cx.update(|_, app| {
            assert!(crate::workspaces::set_tab_group_name(
                app,
                workspace_id,
                Path::new("/work/project/.git"),
                name,
            ));
        });
        for _ in 0..4 {
            test_support::redraw(cx);
        }
        let width = cx.debug_bounds("repo_tab_group_1").unwrap().size.width;
        if name.is_empty() {
            assert_eq!(width, original);
        } else {
            assert!(width > original);
        }
        visible(cx, "repo_tab_24");
    }
    let label = cx.debug_bounds("repo_tab_label_24").unwrap();
    assert!(
        label.size.width >= px(84.0),
        "branch space at the tab width floor: {label:?}"
    );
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
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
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
    cx.simulate_event(gpui::ScrollEvent {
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

fn middle_click_header(cx: &mut gpui::VisualTestContext) {
    let point = cx.debug_bounds("repo_tab_group_1").unwrap().center();
    let modifiers = gpui::Modifiers::default();
    cx.simulate_mouse_move(point, None, modifiers);
    cx.simulate_mouse_down(point, gpui::MouseButton::Middle, modifiers);
    cx.simulate_mouse_up(point, gpui::MouseButton::Middle, modifiers);
    test_support::redraw(cx);
}

#[gpui::test]
fn repo_tab_close_group_lists_hidden_members_and_only_closes_after_consent(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    state.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_1").is_none());
    let source = cx.update(|window, app| {
        let focus = app.focus_handle();
        window.focus(&focus, app);
        focus
    });
    open_repo_tab_context_menu(cx, "repo_tab_group_1");
    click_debug_selector(cx, "context_menu_close_group");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_group_close_tab_1").is_some());
    assert!(cx.debug_bounds("repo_group_close_tab_3").is_some());
    assert!(cx.debug_bounds("repo_group_close_tab_2").is_none());
    assert_eq!(store.snapshot().active_repo, Some(RepoId(2)));
    click_debug_selector(cx, "repo_group_close_cancel");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_group_close_confirm").is_none());
    cx.update(|window, _| assert!(source.is_focused(window)));
    assert_eq!(store.snapshot().repos.len(), 3);
    middle_click_header(cx);
    assert!(cx.debug_bounds("repo_group_close_tab_3").is_some());
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_group_close_confirm").is_none());
    cx.update(|window, _| assert!(source.is_focused(window)));
    assert_eq!(store.snapshot().repos.len(), 3);
    middle_click_header(cx);
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repo_tab_order(), [RepoId(2)]);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(2)));
}

#[gpui::test]
fn repo_tab_group_keyboard_disclosure_and_context_menu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_tab_3").is_none());
    for (key, expanded) in [("enter", true), ("space", false)] {
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gitcomet_ui_kit::modifiers::parse_keystroke(key).unwrap(),
        });
        test_support::redraw(cx);
        assert_eq!(cx.debug_bounds("repo_tab_3").is_some(), expanded, "{key}");
    }
    cx.simulate_keystrokes("shift-f10");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("context_menu_close_group").is_some());
    cx.simulate_keystrokes("enter");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_group_close_tab_3").is_some());
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert_eq!(store.snapshot().repos.len(), 3);
}

#[gpui::test]
fn repo_tab_group_menu_edits_the_originating_workspace_even_in_a_short_settings_window(
    cx: &mut gpui::TestAppContext,
) {
    use std::ops::Deref;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    let paths = state
        .repos
        .iter()
        .map(|repo| repo.spec.workdir.clone())
        .collect::<Vec<_>>();
    let mut other = session::Workspace::new(paths.clone());
    other.last_activation_order = 10;
    let other_id = other.id;
    let id = cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        crate::workspaces::initialize_for_test(app, vec![other]);
        crate::workspaces::sync_window(app, window.window_handle().window_id(), None, paths, None)
            .unwrap()
    });
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    let settings = cx.update(|_, app| {
        settings_window::open_settings_window_to_workspace(app, other_id);
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<settings_window::SettingsWindowView>())
            .unwrap()
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    settings_cx.update(|window, _| window.activate_window());
    settings_cx.simulate_resize(gpui::size(px(660.), px(460.)));
    test_support::redraw(&mut settings_cx);
    test_support::click_with(
        &mut settings_cx,
        "settings_window_nav_search",
        gpui::Modifiers::default(),
    );
    settings_cx.simulate_keystrokes("d i f f");
    settings_cx.run_until_parked();
    test_support::redraw(&mut settings_cx);
    assert!(
        settings_cx
            .debug_bounds("settings_window_nav_workspaces")
            .is_none()
    );
    click_debug_selector(cx, "repo_tab_group_1");
    test_support::redraw(cx);
    cx.simulate_keystrokes("shift-f10");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("context_menu_rename_group").is_some());
    assert!(cx.debug_bounds("context_menu_close_group").is_some());
    cx.simulate_keystrokes("down enter");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("repo_group_close_tab_3").is_some());
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    cx.simulate_keystrokes("shift-f10");
    test_support::redraw(cx);
    cx.simulate_keystrokes("enter");
    settings_cx.run_until_parked();
    let platform = settings_cx.cx.test_window(*settings.deref());
    for _ in 0..4 {
        test_support::redraw(&mut settings_cx);
        platform.simulate_scheduled_frame();
        settings_cx.run_until_parked();
    }
    assert!(
        settings_cx
            .debug_bounds("settings_window_nav_workspaces")
            .is_some()
    );
    let row = settings_cx.debug_bounds("workspace_tab_group_0").unwrap();
    let viewport = settings_cx.debug_bounds("settings_window_scroll").unwrap();
    assert!(
        row.top() >= viewport.top() && row.bottom() <= viewport.bottom(),
        "editor {row:?} outside {viewport:?}"
    );
    settings_cx.simulate_keystrokes("c o r e enter");
    settings_cx.run_until_parked();
    test_support::redraw(cx);
    cx.update(|_, app| {
        let workspace = crate::workspaces::workspace(app, id).unwrap();
        assert_eq!(
            workspace.tab_group_names[Path::new("/work/project/.git")],
            "core"
        );
        assert!(
            crate::workspaces::workspace(app, other_id)
                .unwrap()
                .tab_group_names
                .is_empty()
        );
    });
    assert!(cx.debug_bounds("repo_tab_group_count_1").is_some());
    assert!(cx.debug_bounds("repo_tab_3").is_none());
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
}

#[gpui::test]
fn repo_tab_close_group_rejects_an_outdated_list_even_before_the_next_draw(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    state
        .repos
        .push(checkout(4, "/work/extra", "hotfix", "/work/project"));
    store.replace_snapshot_for_test(Arc::new(state));
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repos.len(), 4);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert!(cx.debug_bounds("repo_group_close_confirm").is_none());
}

#[gpui::test]
fn repo_tab_close_group_asks_about_running_git_operations_after_consent(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    state.repos[2].push_in_flight = 1;
    store.replace_snapshot_for_test(Arc::new(state));
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("close_guard_reasons").is_some());
    assert_eq!(store.snapshot().repos.len(), 3);
    click_debug_selector(cx, "close_guard_cancel");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repos.len(), 3);
}

#[gpui::test]
fn repo_tab_close_group_rechecks_membership_after_a_second_confirmation(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    state.repos[2].push_in_flight = 1;
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    click_debug_selector(cx, "repo_group_close_confirm");
    test_support::redraw(cx);
    assert!(cx.debug_bounds("close_guard_reasons").is_some());
    state.repos[2].common_dir = Some(Arc::from(Path::new("/other/project/.git")));
    store.replace_snapshot_for_test(Arc::new(state));
    click_debug_selector(cx, "close_guard_confirm");
    test_support::drain_store_worker(&view, cx);
    assert_eq!(store.snapshot().repos.len(), 3);
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
}

#[gpui::test]
fn repo_tab_close_group_keeps_every_checkout_and_both_actions_in_a_long_list(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = interleaved();
    state.git_runtime = available_git_runtime_state();
    for index in 4..=24 {
        state.repos.push(checkout(
            index,
            &format!("/work/tree-{index}"),
            &format!("feat/{index}"),
            "/work/project",
        ));
    }
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    middle_click_header(cx);
    let list = cx.debug_bounds("repo_group_close_list").unwrap();
    let last = cx.debug_bounds("repo_group_close_tab_24").unwrap();
    assert!(last.bottom() > list.bottom());
    cx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-5000.0))),
        ..Default::default()
    });
    test_support::redraw(cx);
    let last = cx.debug_bounds("repo_group_close_tab_24").unwrap();
    assert!(list.contains(&last.center()));
    cx.simulate_keystrokes("home");
    test_support::redraw(cx);
    let first = cx.debug_bounds("repo_group_close_tab_1").unwrap();
    assert!(list.contains(&first.center()));
    cx.simulate_keystrokes("pagedown");
    test_support::redraw(cx);
    let first = cx.debug_bounds("repo_group_close_tab_1").unwrap();
    assert!(!list.contains(&first.center()));
    cx.simulate_keystrokes("end");
    test_support::redraw(cx);
    let last = cx.debug_bounds("repo_group_close_tab_24").unwrap();
    assert!(list.contains(&last.center()));
    cx.simulate_click(
        gpui::point(list.right() - px(8.0), list.top() + px(6.0)),
        gpui::Modifiers::default(),
    );
    test_support::redraw(cx);
    let first = cx.debug_bounds("repo_group_close_tab_1").unwrap();
    assert!(
        list.contains(&first.center()),
        "scrollbar must return to the first checkout"
    );
    for id in ["repo_group_close_confirm", "repo_group_close_cancel"] {
        let bounds = cx.debug_bounds(id).unwrap();
        assert!(bounds.top() >= list.bottom());
        assert!(bounds.bottom() <= cx.update(|window, _| window.viewport_size().height));
    }
}

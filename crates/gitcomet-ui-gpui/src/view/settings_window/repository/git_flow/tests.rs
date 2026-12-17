use super::super::{RepositorySettings, show};
use super::*;
use crate::view::settings_window::open_settings_window_to_workspace;
use crate::view::test_support::{self, TestBackend};
use crate::view::{RepoPopoverKind, SettingsWindowView};
use gitcomet_core::domain::{Branch, CommitId, RepoSpec, RepositoryMode};
use gitcomet_core::git_flow::inputs::{ConfigEntry, GitFlowInputs, SharedFlowFile};
use gitcomet_core::git_flow::{settings::FlowPreset, snapshot::GitFlowSnapshot};
use gitcomet_state::model::RepositoryKey;
use gitcomet_state::{
    model::{RepoId, RepoState},
    session,
    store::AppStore,
};
use gpui::{App, Entity};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;

fn checkout(path: PathBuf, id: u64) -> RepoState {
    let mut repo = RepoState::new_opening(RepoId(id), RepoSpec { workdir: path });
    repo.open = Loadable::Ready(());
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "main".into(),
        target: CommitId(Arc::from("1".repeat(40))),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot::default()));
    repo
}

fn target(repo: &RepoState) -> RepositorySettingsTarget {
    RepositorySettingsTarget {
        key: repo.repository_key(),
        workdir: repo.spec.workdir.clone(),
        linked: repo.is_linked_worktree,
        custom_name: None,
    }
}

#[test]
fn availability_requires_the_selected_checkout_and_a_live_snapshot() {
    let repo = checkout("/work/release".into(), 7);
    let mut target = target(&repo);
    let mut state = AppState::test_default();
    assert_eq!(Status::for_checkout(&target, &state), Status::Closed);
    state.repos.push(repo);
    assert_eq!(Status::for_checkout(&target, &state), Status::Activate);
    state.active_repo = Some(state.repos[0].id);
    state.repos[0].set_backend_parked_for_test(true);
    assert_eq!(Status::for_checkout(&target, &state), Status::Activate);
    state.repos[0].set_backend_parked_for_test(false);
    assert!(matches!(
        Status::for_checkout(&target, &state),
        Status::Setup(_)
    ));
    state.repos[0].local_actions_in_flight = 1;
    assert_eq!(Status::for_checkout(&target, &state), Status::Loading);
    state.repos[0].loads_in_flight.request(LoadKind::GitFlow);
    state.repos[0].local_actions_in_flight = 0;
    assert_eq!(Status::for_checkout(&target, &state), Status::Loading);
    state.repos[0].loads_in_flight.finish(LoadKind::GitFlow);
    assert_eq!(
        Status::for_checkout(&target, &state).action(),
        Some("Set up…")
    );
    for kind in [
        LoadKind::Branches,
        LoadKind::RemoteBranches,
        LoadKind::GitFlow,
    ] {
        state.repos[0].loads_in_flight.request(kind);
        assert_eq!(Status::for_checkout(&target, &state), Status::Loading);
        state.repos[0].loads_in_flight.finish(kind);
    }
    state.repos[0].git_flow_needs_refresh = true;
    assert_eq!(
        Status::for_checkout(&target, &state).action(),
        Some("Refresh")
    );
    state.repos[0].git_flow_needs_refresh = false;
    state.repos[0].remote_branches = Loadable::NotLoaded;
    assert_eq!(
        Status::for_checkout(&target, &state).action(),
        Some("Refresh")
    );
    state.repos[0].remote_branches = Loadable::Ready(Arc::new(vec![]));
    state.repos[0].branches = Loadable::Ready(Arc::new(Vec::new()));
    assert_eq!(
        Status::for_checkout(&target, &state),
        Status::Unavailable(availability::NO_COMMITS.into())
    );
    state.repos[0].git_flow = Loadable::NotLoaded;
    assert_eq!(
        Status::for_checkout(&target, &state).action(),
        Some("Refresh")
    );
    state.repos[0].git_flow = Loadable::Error("unreadable".into());
    assert_eq!(
        Status::for_checkout(&target, &state),
        Status::Refresh("unreadable".into())
    );
    state.repos[0].repository_mode = Some(RepositoryMode::Bare);
    assert_eq!(
        Status::for_checkout(&target, &state),
        Status::Unavailable(WORKING_TREE_REQUIRED_MESSAGE.into())
    );
    target.key = RepositoryKey::CommonDir("/work/another/.git".into());
    assert_eq!(Status::for_checkout(&target, &state).action(), None);
}

fn publish(view: &Entity<GitCometView>, repos: Vec<RepoState>, cx: &mut gpui::VisualTestContext) {
    let state = Arc::new(AppState {
        active_repo: repos.first().map(|repo| repo.id),
        repos,
        ..AppState::test_default()
    });
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.store.replace_snapshot_for_test(state.clone());
            test_support::push_test_state(view, state, cx);
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn editor_window(cx: &App) -> gpui::WindowHandle<RepositoryWindow> {
    cx.windows()
        .into_iter()
        .find_map(|handle| handle.downcast::<RepositoryWindow>())
        .unwrap()
}

#[gpui::test]
fn opening_a_saved_checkout_restores_its_workspace_and_leaves_the_other_window_alone(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, _, _) = super::super::tests::fixture();
    let (other, _, _) = super::super::tests::fixture();
    let path = dir.path().to_path_buf();
    #[cfg(unix)]
    let path = {
        let link = other.path().join("link");
        std::os::unix::fs::symlink(path, &link).unwrap();
        link
    };
    let normalized = crate::app::normalize_repository_open_path(path.clone());
    let mut workspace = session::Workspace::new(vec![other.path().to_owned(), path.clone()]);
    workspace.active_repository = Some(other.path().to_owned());
    workspace.restore_on_launch = false;
    let id = workspace.id;
    let backend = Arc::new(gitcomet_git_gix::GixBackend);
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        crate::app::install_app_shortcuts_for_test(app, backend.clone());
    });
    let (store, events) = AppStore::new_test(backend);
    let (unrelated, _) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|app| {
        open_settings_window_to_workspace(app, id);
        let origin = app
            .windows()
            .into_iter()
            .find(|window| window.downcast::<SettingsWindowView>().is_some())
            .unwrap();
        super::super::open(path, origin, app);
    });
    cx.run_until_parked();
    let editor = cx.update(|app| editor_window(app));
    crate::ui_runtime::with_override(
        crate::ui_runtime::UiRuntime::deterministic_auto_restore(),
        || {
            editor
                .update(cx, |view, _, cx| {
                    assert_eq!(view.target.workdir, normalized);
                    assert_eq!(view.flow.status, Status::OpenWorkspace);
                    view.open_git_flow(cx);
                })
                .unwrap();
            cx.run_until_parked();
        },
    );
    let restored = cx.update(|app| {
        assert!(crate::workspaces::is_open_in_a_window(app, id));
        assert!(unrelated.read(app).store.snapshot().repos.is_empty());
        app.windows()
            .into_iter()
            .filter_map(|window| window.downcast::<GitCometView>())
            .find(|handle| {
                crate::workspaces::with_workspace_for_window(app, handle.window_id(), |workspace| {
                    workspace.id
                }) == Some(id)
            })
            .unwrap()
    });
    let store = restored
        .read_with(cx, |view, _| view.store.clone())
        .unwrap();
    store.disable_repo_monitors_for_test();
    let snapshot = super::super::tests::wait_for_active_checkout(&store, || cx.run_until_parked());
    let active = snapshot
        .repos
        .iter()
        .find(|repo| Some(repo.id) == snapshot.active_repo)
        .unwrap();
    assert_eq!(active.spec.workdir, normalized);
    assert_eq!(snapshot.repos.len(), 2);
    cx.update(|app| assert!(unrelated.read(app).store.snapshot().repos.is_empty()));
}

#[gpui::test]
fn the_selected_workspace_owns_the_dialog_even_after_another_window_was_focused(
    cx: &mut gpui::TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    cx.update(|app| crate::workspaces::initialize_for_test(app, vec![]));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, main) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo = checkout(path.clone(), 17);
    let target = target(&repo);
    publish(&first, vec![repo], main);
    let workspace = main.update(|window, app| {
        crate::workspaces::with_workspace_for_window(
            app,
            window.window_handle().window_id(),
            |workspace| workspace.id,
        )
        .unwrap()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (second, other) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut stale = checkout(path.clone(), 44);
    stale.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot {
        config: Some(FlowPreset::Classic.config("master")),
        ..Default::default()
    }));
    publish(&second, vec![stale], other);
    other.update(|window, app| {
        crate::app::mark_gitcomet_window_focused(app, window.window_handle().window_id());
        show(
            RepositorySettings::shared(Arc::new(TestBackend)),
            target,
            Some(WorkspaceSource {
                id: workspace,
                path,
            }),
            app,
        );
    });
    let handle = cx.update(|app| editor_window(app));
    handle
        .update(cx, |view, _, cx| view.open_git_flow(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| {
        assert!(matches!(
            test_support::popover_kind(first.read(app), app),
            Some(PopoverKind::Repo {
                repo_id: RepoId(17),
                kind: RepoPopoverKind::GitFlow(GitFlowPopoverKind::Setup)
            })
        ));
        assert!(test_support::popover_kind(second.read(app), app).is_none());
    });
}

#[gpui::test]
fn routing_follows_the_requested_tab_and_tracks_setup_and_close(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let first = checkout(temp.path().join("first"), 4);
    let mut second = checkout(temp.path().join("second"), 7);
    second.is_linked_worktree = true;
    second.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot {
        config: Some(FlowPreset::Classic.config("master")),
        ..Default::default()
    }));
    let target = target(&second);
    let settings = RepositorySettings::shared(Arc::new(TestBackend));
    cx.update(|app| show(settings, target, None, app));
    let handle = cx.update(|app| editor_window(app));
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    let status = |editor: &mut gpui::VisualTestContext| {
        handle
            .read_with(editor, |view, _| view.flow.status.clone())
            .unwrap()
    };
    assert_eq!(status(&mut editor), Status::Closed);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, main) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    publish(&view, vec![first.clone(), second.clone()], main);
    assert_eq!(status(&mut editor), Status::Activate);
    test_support::redraw(&mut editor);
    test_support::click_with(
        &mut editor,
        "settings_window_nav_git_flow",
        gpui::Modifiers::default(),
    );
    let button = editor.debug_bounds("repository_git_flow_action").unwrap();
    editor.simulate_click(button.center(), gpui::Modifiers::default());
    editor.run_until_parked();
    main.update(|_, app| assert!(!test_support::popover_is_open(view.read(app), app)));
    second.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot::from_inputs(&GitFlowInputs {
        shared_file: SharedFlowFile::Present(vec![
            ConfigEntry::new("gitflow.branch.master", Some("main")),
            ConfigEntry::new("gitflow.prefix.feature", Some("from-worktree/")),
        ]),
        ..GitFlowInputs::default()
    })));
    second.loads_in_flight.request(LoadKind::RemoteBranches);
    publish(&view, vec![second.clone(), first.clone()], main);
    assert_eq!(status(&mut editor), Status::Loading);
    second.loads_in_flight.finish(LoadKind::RemoteBranches);
    publish(&view, vec![second.clone(), first.clone()], main);
    assert!(matches!(status(&mut editor), Status::Setup(_)));
    test_support::redraw(&mut editor);
    let button = editor.debug_bounds("repository_git_flow_action").unwrap();
    editor.simulate_click(button.center(), gpui::Modifiers::default());
    editor.run_until_parked();
    test_support::redraw(main);
    assert!(main.debug_bounds("git_flow_preset_shared").is_some());
    let owner = main.update(|window, _| window.window_handle());
    editor.update(|window, _| window.activate());
    editor.run_until_parked();
    assert_eq!(
        editor.cx.update(|app| app.active_window()),
        Some(*handle.deref())
    );
    test_support::redraw(&mut editor);
    assert!(editor.debug_bounds("repository_git_flow_action").is_none());
    let show = editor
        .debug_bounds("repository_git_flow_show_window")
        .unwrap();
    editor.simulate_click(show.center(), gpui::Modifiers::default());
    editor.run_until_parked();
    assert_eq!(editor.cx.update(|app| app.active_window()), Some(owner));
    main.update(|_, app| {
        let root = view.read(app);
        assert!(matches!(
            test_support::popover_kind(root, app),
            Some(PopoverKind::Repo {
                repo_id: RepoId(7),
                kind: RepoPopoverKind::GitFlow(GitFlowPopoverKind::Setup)
            })
        ));
        root.popover_host
            .clone()
            .update(app, |host, cx| host.close_popover(cx));
    });
    editor.run_until_parked();
    test_support::redraw(&mut editor);
    assert!(
        editor
            .debug_bounds("repository_git_flow_show_window")
            .is_none()
    );
    assert!(editor.debug_bounds("repository_git_flow_action").is_some());
    second.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot {
        config: Some(FlowPreset::Classic.config("main")),
        ..Default::default()
    }));
    publish(&view, vec![second.clone(), first.clone()], main);
    assert!(matches!(status(&mut editor), Status::Configured(_)));
    second.git_flow_rev += 1;
    second.git_flow = Loadable::Ready(Arc::new(GitFlowSnapshot {
        config: Some(FlowPreset::Classic.config("production")),
        ..Default::default()
    }));
    main.update(|_, app| {
        view.read(app)
            .store
            .replace_snapshot_for_test(Arc::new(AppState {
                active_repo: Some(second.id),
                repos: vec![second.clone(), first.clone()],
                ..AppState::test_default()
            }));
    });
    handle
        .update(&mut editor, |view, _, cx| view.open_git_flow(cx))
        .unwrap();
    editor.run_until_parked();
    main.update(|_, app| assert!(!test_support::popover_is_open(view.read(app), app)));
    publish(&view, vec![second, first.clone()], main);
    handle
        .update(&mut editor, |view, _, cx| view.open_git_flow(cx))
        .unwrap();
    editor.run_until_parked();
    main.update(|_, app| {
        assert!(matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::Repo {
                repo_id: RepoId(7),
                kind: RepoPopoverKind::GitFlow(GitFlowPopoverKind::Settings)
            })
        ));
    });
    publish(&view, vec![first], main);
    assert_eq!(status(&mut editor), Status::Closed);
}

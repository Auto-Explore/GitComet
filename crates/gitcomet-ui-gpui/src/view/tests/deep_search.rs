//! The Deep search dialog: its shortcut, focus, closing paths, and the search
//! typing starts.

use super::*;
use gitcomet_core::deep_search::DeepSearchReach;
use gitcomet_state::model::Loadable;

fn deep_search_is_open(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> bool {
    cx.update(|_window, app| test_support::deep_search_is_open(view.read(app), app))
}

fn open_deep_search(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) {
    cx.simulate_keystrokes("secondary-shift-f");
    test_support::redraw(cx);
    assert!(
        deep_search_is_open(cx, view),
        "expected secondary-shift-f to open Deep search"
    );
}

fn window_with_repo(
    cx: &mut gpui::TestAppContext,
) -> (
    AppStore,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(Arc::clone(&backend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    install_app_shortcuts_for_test(cx, Arc::clone(&backend));
    install_repo_tab_test_state(&store, &view, cx, RepoId(1));
    (store, view, cx)
}

#[gpui::test]
fn deep_search_opens_on_its_shortcut_and_takes_focus(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = window_with_repo(cx);
    open_deep_search(cx, &view);
    assert!(cx.debug_bounds("modal_scrim").is_some(), "the shared scrim");
    assert!(cx.debug_bounds("deep_search_title").is_some(), "the title");
    assert!(
        cx.debug_bounds("deep_search_status").is_some(),
        "the status line"
    );
    let input_focus = cx.update(|_window, app| {
        view.read(app)
            .deep_search_dialog
            .read(app)
            .query_input
            .read(app)
            .focus_handle()
    });
    cx.update(|window, app| {
        assert_eq!(
            window.focused(app),
            Some(input_focus),
            "the query has focus"
        );
    });
}

#[gpui::test]
fn deep_search_toggles_and_escapes_without_latching(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = window_with_repo(cx);
    open_deep_search(cx, &view);
    cx.simulate_keystrokes("secondary-shift-f");
    test_support::redraw(cx);
    assert!(!deep_search_is_open(cx, &view), "the shortcut closes it");

    open_deep_search(cx, &view);
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert!(!deep_search_is_open(cx, &view), "escape closes it");
    open_deep_search(cx, &view);
}

#[gpui::test]
fn deep_search_and_the_other_modals_never_stack(cx: &mut gpui::TestAppContext) {
    let (_store, view, cx) = window_with_repo(cx);
    open_deep_search(cx, &view);
    cx.simulate_keystrokes("secondary-p");
    test_support::redraw(cx);
    assert!(
        view.read_with(cx, |view, _| view.command_palette_open),
        "palette opens"
    );
    assert!(!deep_search_is_open(cx, &view), "and closes Deep search");

    open_deep_search(cx, &view);
    assert!(
        !view.read_with(cx, |view, _| view.command_palette_open),
        "Deep search closes the palette"
    );
    cx.simulate_keystrokes("secondary-g");
    test_support::redraw(cx);
    assert!(!deep_search_is_open(cx, &view), "Go to closes Deep search");
}

/// Typing starts a search once it pauses, without commit changes; Enter adds
/// them. Hiding the dialog keeps the search.
#[gpui::test]
fn typing_starts_the_tabs_search_and_escape_keeps_it(cx: &mut gpui::TestAppContext) {
    let (store, view, cx) = window_with_repo(cx);
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));
    open_deep_search(cx, &view);
    cx.simulate_input("needle");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    let query = |store: &AppStore| store.snapshot().repos[0].deep_search.query.clone();
    wait_until("the typed search reaches the store", || {
        query(&store).is_some_and(|query| query.text == "needle")
    });
    let typed = query(&store).unwrap();
    assert!(!typed.sources.changes, "typing leaves out commit changes");
    assert!(typed.sources.contents && typed.sources.paths && typed.sources.messages);

    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert!(!deep_search_is_open(cx, &view));
    assert_eq!(
        query(&store).map(|query| query.text),
        Some("needle".to_owned()),
        "hiding the dialog keeps the search"
    );
    open_deep_search(cx, &view);
    let shown = cx.update(|_window, app| {
        view.read(app)
            .deep_search_dialog
            .read(app)
            .query_input
            .read(app)
            .text()
            .to_owned()
    });
    assert_eq!(shown, "needle", "reopening shows the tab's search");
}

#[gpui::test]
fn the_workspace_scope_searches_the_window_and_stays_across_tab_switches(
    cx: &mut gpui::TestAppContext,
) {
    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(Arc::clone(&backend));
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    install_app_shortcuts_for_test(cx, Arc::clone(&backend));
    let mut state = AppState {
        active_repo: Some(RepoId(1)),
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    };
    for ix in 1..=2 {
        let mut repo = RepoState::new_opening(
            RepoId(ix),
            RepoSpec {
                workdir: PathBuf::from(format!("/tmp/deep-search-workspace-{ix}")),
            },
        );
        repo.open = Loadable::Ready(());
        state.repos.push(repo);
    }
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_snapshot(cx, &view);
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));

    open_deep_search(cx, &view);
    let dialog = cx.update(|_window, app| view.read(app).deep_search_dialog.clone());
    cx.update(|window, app| {
        dialog.update(app, |dialog, cx| {
            dialog.choose_reach_for_test(DeepSearchReach::Workspace, window, cx)
        })
    });
    cx.simulate_input("needle");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    wait_until("the workspace search reaches the store", || {
        store
            .snapshot()
            .workspace_search
            .query
            .as_ref()
            .is_some_and(|query| query.text == "needle")
    });
    let snapshot = store.snapshot();
    assert_eq!(
        snapshot.workspace_search.query.as_ref().unwrap().reach,
        DeepSearchReach::Workspace
    );
    assert!(
        snapshot
            .repos
            .iter()
            .all(|repo| repo.deep_search.query.is_none()),
        "a workspace search leaves the tabs' own searches alone"
    );

    // Another tab comes to the front: the dialog keeps the workspace search.
    let mut next = (*store.snapshot()).clone();
    next.active_repo = Some(RepoId(2));
    store.replace_snapshot_for_test(Arc::new(next));
    sync_view_snapshot(cx, &view);
    let (reach, text) = cx.update(|_window, app| {
        let dialog = dialog.read(app);
        (
            dialog.reach_for_test(),
            dialog.query_input.read(app).text().to_owned(),
        )
    });
    assert_eq!(reach, DeepSearchReach::Workspace);
    assert_eq!(text, "needle");
}

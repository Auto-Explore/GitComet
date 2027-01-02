use super::*;
use gitcomet_extension_api::Registry;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};

use crate::view::test_support::{drain_store_worker, redraw};

/// A window showing one repository's History of `commits` commits, the log's
/// last page, in `scope`.
fn history_of(
    cx: &mut gpui::TestAppContext,
    commits: usize,
    scope: LogScope,
) -> (Entity<GitCometView>, AppStore, &mut VisualTestContext) {
    // A window gets an extension host once some extension is installed.
    cx.update(|cx| {
        let registry = Registry::build(vec![Box::new(
            gitcomet_extension_example::review::ReviewExtension,
        )])
        .unwrap();
        crate::view::extension_host::install(registry, cx);
    });
    let (store, events) = AppStore::new_test(Arc::new(BlockingBackend));
    let store_for_view = store.clone();
    let (view, cx) =
        cx.open_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    let commits = (0..commits)
        .map(|ix| commit(&format!("c{ix:03}"), &[], &format!("commit {ix:03}")))
        .collect::<Vec<_>>();
    let page = Arc::new(log_page(commits, None));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/history-host-reveal"),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.history_state.history_scope = scope;
    repo.branches = Loadable::Ready(Arc::new(vec![branch("main", "c000")]));
    repo.branches_rev = 1;
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.remote_branches_rev = 1;
    repo.tags = Loadable::Ready(Arc::new(Vec::new()));
    repo.tags_rev = 1;
    repo.worktrees = Loadable::Ready(Arc::new(Vec::new()));
    repo.submodules = Loadable::Ready(Arc::new(Vec::new()));
    repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
    repo.history_state.log = Loadable::Ready(Arc::clone(&page));
    repo.history_state.log_rev = 1;
    repo.history_state.log = Loadable::Ready(page);
    repo.history_state.log_rev = 1;
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    });
    store.replace_snapshot_for_test(Arc::clone(&state));
    cx.update(|_window, app| {
        let ui_model = view.read(app).ui_model.clone();
        ui_model.update(app, |model, cx| model.set_state(Arc::clone(&state), cx));
    });
    cx.run_until_parked();
    ensure_history_cache_for_tests(cx, &view, state);
    wait_until(cx, "history rows", |cx| {
        cx.debug_bounds("history_row_3").is_some()
    });
    (view, store, cx)
}

fn reveal(view: &Entity<GitCometView>, commit: &str, cx: &mut VisualTestContext) {
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let repository = cx
        .update(|_window, app| host.active_repository(app))
        .unwrap()
        .expect("the repository is open");
    cx.update(|_window, app| host.reveal_commit(&repository, &CommitId(commit.into()), app))
        .expect("the repository is open");
    for _ in 0..4 {
        cx.run_until_parked();
        redraw(cx);
    }
}

/// An extension shows a commit as the sidebar shows a branch's tip: History
/// in place of the view it was on, the commit selected and scrolled to, far
/// down the log, and History's mode as it was.
#[gpui::test]
fn an_extension_reveals_a_commit_selected_and_in_view(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = history_of(cx, 200, LogScope::FullReachable);
    assert!(
        cx.debug_bounds("history_row_150").is_none(),
        "not drawn yet"
    );
    let tab = cx
        .debug_bounds("repository_view_0")
        .expect("the example's view tab")
        .center();
    cx.simulate_click(tab, gpui::Modifiers::default());
    // A reveal waits until the store has seen the navigation before it.
    drain_store_worker(&view, cx);
    assert!(cx.debug_bounds("example_review_view").is_some());

    reveal(&view, "c150", cx);
    // The store selects the commit on its worker, then the view follows.
    drain_store_worker(&view, cx);
    wait_until(cx, "History to be shown again", |cx| {
        cx.debug_bounds("example_review_view").is_none()
    });
    let selected = store.snapshot().repos[0]
        .history_state
        .selected_commit
        .clone();
    assert_eq!(selected, Some(CommitId("c150".into())));
    wait_until(cx, "its row to be scrolled into view", |cx| {
        cx.debug_bounds("history_row_150").is_some()
    });
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::FullReachable,
        "a commit History shows leaves its mode alone"
    );
}

/// The store's answer to a reveal: `reference` names the commit `id`.
fn resolve(store: &AppStore, reference: &str, id: &CommitId) {
    store.dispatch(Msg::Internal(
        gitcomet_state::msg::InternalMsg::CommitRevealResolved {
            repo_id: RepoId(1),
            reference: CommitId(reference.into()),
            result: Ok(gitcomet_core::domain::CommitDetails {
                id: id.clone(),
                message: "Review change".into(),
                author_name: "Test".into(),
                author_email: "test@example.invalid".into(),
                authored_at_unix: 0,
                committed_at: String::new(),
                committed_at_unix: 0,
                parent_ids: vec![],
                files: vec![],
            }),
        },
    ));
}

fn toasts(view: &Entity<GitCometView>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .toasts_for_tests(app)
            .into_iter()
            .map(|(_, message)| message)
            .collect()
    })
}

fn pending_reveal(view: &Entity<GitCometView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .pending_history_reveal
            .is_some()
    })
}

/// Shows the indexed log of `refresh::indexed_fixture` in place of the pages.
fn show_indexed(
    view: &Entity<GitCometView>,
    store: &AppStore,
    cx: &mut VisualTestContext,
) -> Vec<Commit> {
    let (index, commits) = refresh::indexed_fixture(6);
    let mut state = (*store.snapshot()).clone();
    state.repos[0].history_state.log = Loadable::Ready(Arc::new(log_page(commits.clone(), None)));
    state.repos[0].history_state.log_rev += 1;
    install_index(&mut state, index);
    store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, view);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    wait_until(cx, "indexed history", |cx| {
        cx.update(|_, app| history.read(app).indexed.presentation.is_some())
    });
    commits
}

/// A commit outside History's mode, with every page of it loaded, switches
/// History to all branches, as a sidebar click on another branch does. History
/// widens only for the commit the reference names, so it waits for the answer.
#[gpui::test]
fn a_commit_history_leaves_out_shows_all_branches(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = history_of(cx, 6, LogScope::FullReachable);

    reveal(&view, "elsewhere", cx);
    drain_store_worker(&view, cx);
    sync_view_with_store(cx, &view);
    drain_store_worker(&view, cx);
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::FullReachable
    );
    resolve(&store, "elsewhere", &CommitId("elsewhere".into()));
    wait_for_store(cx, &view, "History to show all branches", || {
        store.snapshot().repos[0].history_state.history_scope == LogScope::AllBranches
    });
}

/// A reference Git resolves, such as a branch name, is not an id History can
/// find among its rows. History looks for the commit the reference names.
#[gpui::test]
fn a_reference_by_name_scrolls_to_the_row_of_its_commit(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = history_of(cx, 200, LogScope::FullReachable);
    assert!(cx.debug_bounds("history_row_150").is_none());

    reveal(&view, "feature", cx);
    drain_store_worker(&view, cx);
    resolve(&store, "feature", &CommitId("c150".into()));
    wait_for_store(cx, &view, "the reveal to end at the row", || {
        let state = store.snapshot();
        let history = &state.repos[0].history_state;
        history.selected_commit == Some(CommitId("c150".into())) && history.reveal_target.is_none()
    });
    wait_until(cx, "the row to be scrolled into view", |cx| {
        cx.debug_bounds("history_row_150").is_some()
    });
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::FullReachable,
        "a commit History shows leaves its mode alone"
    );
    assert_eq!(toasts(&view, cx), Vec::<String>::new());
    assert!(!pending_reveal(&view, cx));
}

#[gpui::test]
fn a_reference_by_name_finds_its_commit_in_the_indexed_log(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = history_of(cx, 6, LogScope::AllBranches);
    let commits = show_indexed(&view, &store, cx);
    let id = commits[3].id.clone();

    reveal(&view, "feature", cx);
    drain_store_worker(&view, cx);
    resolve(&store, "feature", &id);
    wait_for_store(cx, &view, "the reveal to end at the row", || {
        let state = store.snapshot();
        let history = &state.repos[0].history_state;
        history.selected_commit.as_ref() == Some(&id) && history.reveal_target.is_none()
    });
    assert_eq!(toasts(&view, cx), Vec::<String>::new());
    assert!(!pending_reveal(&view, cx));
}

/// History stops looking once the store has given the reference up.
#[gpui::test]
fn a_reference_git_cannot_resolve_ends_the_reveal(cx: &mut gpui::TestAppContext) {
    let (view, store, cx) = history_of(cx, 6, LogScope::AllBranches);

    reveal(&view, "nowhere", cx);
    drain_store_worker(&view, cx);
    sync_view_with_store(cx, &view);
    assert!(pending_reveal(&view, cx));
    store.dispatch(Msg::Internal(
        gitcomet_state::msg::InternalMsg::CommitRevealResolved {
            repo_id: RepoId(1),
            reference: CommitId("nowhere".into()),
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("unknown revision".into()),
            )),
        },
    ));
    wait_for_store(cx, &view, "the store to give the reference up", || {
        store.snapshot().repos[0]
            .history_state
            .reveal_target
            .is_none()
    });
    wait_until(cx, "History to stop looking", |cx| {
        !pending_reveal(&view, cx)
    });
    assert_eq!(
        store.snapshot().repos[0].history_state.history_scope,
        LogScope::AllBranches
    );
    assert!(
        toasts(&view, cx)
            .iter()
            .all(|message| !message.contains("no graph row"))
    );
}

#[gpui::test]
fn an_extension_can_show_details_without_a_graph_row(cx: &mut gpui::TestAppContext) {
    unlisted_commit(cx, false);
}

#[gpui::test]
fn an_extension_can_show_details_without_an_indexed_row(cx: &mut gpui::TestAppContext) {
    unlisted_commit(cx, true);
}

fn unlisted_commit(cx: &mut gpui::TestAppContext, indexed: bool) {
    let (view, store, cx) = history_of(cx, 6, LogScope::AllBranches);
    if indexed {
        show_indexed(&view, &store, cx);
    }
    let tab = cx.debug_bounds("repository_view_0").unwrap().center();
    cx.simulate_click(tab, gpui::Modifiers::default());
    drain_store_worker(&view, cx);
    assert!(cx.debug_bounds("example_review_view").is_some());
    cx.update(|_, app| view.update(app, |view, cx| view.set_details_collapsed(true, cx)));
    let id = CommitId("abc1234567890123456789012345678901234567".into());
    reveal(&view, id.as_ref(), cx);
    drain_store_worker(&view, cx);
    assert_eq!(
        store.snapshot().repos[0]
            .history_state
            .reveal_target
            .as_ref(),
        Some(&id)
    );
    resolve(&store, id.as_ref(), &id);
    wait_for_store(cx, &view, "the reveal to end without a row", || {
        store.snapshot().repos[0]
            .history_state
            .reveal_target
            .is_none()
    });
    let state = store.snapshot();
    let history = &state.repos[0].history_state;
    assert_eq!(history.selected_commit.as_ref(), Some(&id));
    assert_eq!(history.commit_details.ready().unwrap().id, id);
    assert_eq!(history.log.ready().unwrap().commits.len(), 6);
    assert!(!cx.update(|_, app| view.read(app).details_collapsed));
    wait_until(cx, "an explanation of the missing graph row", |cx| {
        sync_view_with_store(cx, &view);
        toasts(&view, cx)
            .iter()
            .any(|message| message.contains("no graph row"))
    });
    cx.update(|_, app| view.update(app, |view, cx| view.dispatch_global_nav(false, cx)));
    drain_store_worker(&view, cx);
    wait_until(cx, "one Back to return to Review", |cx| {
        sync_view_with_store(cx, &view);
        cx.debug_bounds("example_review_view").is_some()
    });
}

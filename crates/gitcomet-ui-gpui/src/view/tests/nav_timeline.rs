//! Back and Forward across the window: repository tabs, their views and
//! each repository's own history are one timeline of places.

use super::*;
use crate::view::extension_host;
use crate::view::extension_panels::repo_key;
use crate::view::repository_views::RoutedArea;
use gitcomet_extension_api::*;
use gitcomet_state::model::ViewNavDir;

const STORE_WAIT: Duration = Duration::from_secs(10);

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// One repository view beside History, with no places of its own.
struct Plain;

impl Extension for Plain {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.timeline").unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.repository_view(
            "plain",
            RepositoryViewDescriptor::new("Plain", "", |_, _, cx| cx.new(|_| Blank).into()),
        );
    }
}

fn ready_repo(id: u64) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(id),
        RepoSpec {
            workdir: PathBuf::from(format!("/tmp/nav-timeline-{id}")),
        },
    );
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.open = Loadable::Ready(());
    repo
}

/// A window on a store that holds `repo_count` ready repositories, the
/// first active; what the window dispatches is reduced by that store.
fn open_window(
    cx: &mut gpui::TestAppContext,
    repo_count: u64,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    cx.update(|app| extension_host::install(Registry::build(vec![Box::new(Plain)]).unwrap(), app));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    store.replace_snapshot_for_test(Arc::new(AppState {
        active_repo: Some(RepoId(1)),
        repos: (1..=repo_count).map(ready_repo).collect(),
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    }));
    test_support::install_working_tree_repositories(&store);
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    settle(&view, cx);
    (view, cx)
}

/// Lets the store reduce what the window dispatched and the window take the
/// result, until neither has more to do.
fn settle(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        let store = cx.update(|_, app| view.read(app).store.clone());
        store
            .barrier_for_test()
            .recv_timeout(STORE_WAIT)
            .expect("the store reduced what the window dispatched");
        sync_view_snapshot(cx, view);
    }
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn dispatch(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, msg: Msg) {
    cx.update(|_, app| view.read(app).store.dispatch(msg));
    settle(view, cx);
}

fn switch_tab(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, repo: u64) {
    dispatch(
        view,
        cx,
        Msg::SetActiveRepo {
            repo_id: RepoId(repo),
            at: None,
        },
    );
}

fn select_commit(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    commit: &str,
) {
    dispatch(
        view,
        cx,
        Msg::SelectCommit {
            request_id: None,
            repo_id: RepoId(repo),
            commit_id: CommitId(commit.into()),
        },
    );
}

fn select_view(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    index: Option<usize>,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.select_routed_view(RoutedArea::Main, index, window, cx)
        })
    });
    settle(view, cx);
}

fn step(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, forward: bool) {
    cx.update(|_, app| view.update(app, |this, cx| this.dispatch_global_nav(forward, cx)));
    settle(view, cx);
}

/// What the window shows: the active repository, its selected view, and
/// the commit its History has selected.
fn shown(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> (u64, Option<usize>, Option<String>) {
    cx.update(|_, app| {
        let view = view.read(app);
        let repo = view.active_repo().expect("a repository is active");
        (
            repo.id.0,
            view.repository_view_tabs()
                .expect("a view is registered")
                .selected,
            repo.history_state
                .selected_commit
                .as_ref()
                .map(|commit| commit.as_ref().to_string()),
        )
    })
}

fn can_step(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> [bool; 2] {
    cx.update(|_, app| {
        let view = view.read(app);
        [ViewNavDir::Back, ViewNavDir::Forward].map(|dir| view.timeline_step(dir).is_some())
    })
}

#[gpui::test]
fn back_and_forward_cross_repository_tabs(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    assert_eq!(can_step(&view, cx), [false, false]);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    assert_eq!(shown(&view, cx), (2, None, None));
    assert_eq!(can_step(&view, cx), [true, false]);

    click_debug_selector(cx, "global_nav_back");
    settle(&view, cx);
    assert_eq!(
        shown(&view, cx),
        (1, None, Some("left".into())),
        "Back enters the tab where it was left, not at its tip"
    );
    assert_eq!(can_step(&view, cx), [true, true]);

    click_debug_selector(cx, "global_nav_forward");
    settle(&view, cx);
    assert_eq!(shown(&view, cx), (2, None, None));

    // Back twice more: the tab left, then the place before the commit.
    step(&view, cx, false);
    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, None, None));
    assert_eq!(can_step(&view, cx), [false, true]);
}

#[gpui::test]
fn history_steps_within_a_tab_are_places(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "first");
    select_commit(&view, cx, 1, "second");

    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, None, Some("first".into())));
    step(&view, cx, true);
    assert_eq!(shown(&view, cx), (1, None, Some("second".into())));

    // A new step from the middle drops what was ahead.
    step(&view, cx, false);
    select_commit(&view, cx, 1, "third");
    assert_eq!(can_step(&view, cx), [true, false]);
    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, None, Some("first".into())));
}

#[gpui::test]
fn choosing_a_view_tab_is_a_step(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "shown");
    click_debug_selector(cx, "repository_view_0");
    settle(&view, cx);
    assert_eq!(shown(&view, cx).1, Some(0));

    step(&view, cx, false);
    assert_eq!(
        shown(&view, cx),
        (1, None, Some("shown".into())),
        "Back returns to History as it was left"
    );
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).1, Some(0));

    // The view is the place its tab was left on, and comes back with it.
    switch_tab(&view, cx, 2);
    assert_eq!(shown(&view, cx), (2, None, None));
    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, Some(0), Some("shown".into())));
}

#[gpui::test]
fn back_skips_a_closed_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 3);
    switch_tab(&view, cx, 2);
    switch_tab(&view, cx, 3);
    dispatch(&view, cx, Msg::CloseRepo { repo_id: RepoId(2) });
    assert_eq!(shown(&view, cx).0, 3);

    step(&view, cx, false);
    assert_eq!(shown(&view, cx).0, 1, "the closed tab's place is gone");
    assert_eq!(can_step(&view, cx), [false, true]);
}

/// Removing a worktree closes its tab in the store; the window sees a state
/// without it.
#[gpui::test]
fn back_skips_a_removed_worktrees_tab(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 3);
    switch_tab(&view, cx, 2);
    switch_tab(&view, cx, 3);
    switch_tab(&view, cx, 1);

    let store = cx.update(|_, app| view.read(app).store.clone());
    let mut state = (*store.snapshot()).clone();
    state.repos.retain(|repo| repo.id != RepoId(3));
    store.replace_snapshot_for_test(Arc::new(state));
    settle(&view, cx);

    step(&view, cx, false);
    assert_eq!(shown(&view, cx).0, 2, "Back passes the removed worktree");
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).0, 1);
}

#[gpui::test]
fn closing_the_active_tab_enters_its_neighbour_as_a_step(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    dispatch(&view, cx, Msg::CloseRepo { repo_id: RepoId(2) });
    assert_eq!(shown(&view, cx), (1, None, None), "entered at its tip");

    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, None, Some("left".into())));
}

/// Reviewing a repository's local changes from another tab switches the
/// tab, shows History and clears its selection: one step.
#[gpui::test]
fn reviewing_local_changes_from_another_tab_is_one_step(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    switch_tab(&view, cx, 2);
    select_commit(&view, cx, 2, "picked");
    select_view(&view, cx, Some(0));
    switch_tab(&view, cx, 1);
    select_commit(&view, cx, 1, "here");

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.review_local_changes(RepoId(2), window, cx)
        })
    });
    settle(&view, cx);
    assert_eq!(shown(&view, cx), (2, None, None));

    step(&view, cx, false);
    assert_eq!(
        shown(&view, cx),
        (1, None, Some("here".into())),
        "one Back undoes the whole move"
    );
    step(&view, cx, true);
    assert_eq!(shown(&view, cx), (2, None, None));
}

/// The timeline's current place is what the window shows, whatever led
/// there.
#[gpui::test]
fn the_current_place_follows_what_is_shown(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 2);
    let current = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let view = view.read(app);
            (
                view.nav_timeline.current().cloned(),
                view.shown_place(),
                view.active_repo().map(repo_key),
            )
        })
    };
    for act in 0..6 {
        match act {
            0 => select_commit(&view, cx, 1, "a"),
            1 => switch_tab(&view, cx, 2),
            2 => select_view(&view, cx, Some(0)),
            3 => step(&view, cx, false),
            4 => step(&view, cx, false),
            _ => step(&view, cx, true),
        }
        let (recorded, shown, active) = current(cx);
        assert_eq!(recorded, shown, "after act {act}");
        assert_eq!(recorded.map(|entry| entry.repo), active, "after act {act}");
    }
}

//! Back and Forward across the window: repository tabs, their views and
//! each repository's own history are one timeline of places.

use super::*;
use crate::view::extension_host;
use crate::view::extension_panels::repo_key;
use crate::view::repository_views::RoutedArea;
use gitcomet_extension_api::*;
use gitcomet_state::model::ViewNavDir;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const STORE_WAIT: Duration = Duration::from_secs(10);

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// A place the trail view was asked to show: its key and the number it was
/// recorded with.
type Shown = (String, Option<u32>);

/// Two repository views beside History: `plain` has no places of its own,
/// and `trail` restores the places recorded for it.
#[derive(Clone, Default)]
struct Views {
    /// Each place `trail` was asked to show.
    restored: Rc<RefCell<Vec<Shown>>>,
    /// Keys of places `trail` can no longer show.
    gone: Rc<RefCell<Vec<&'static str>>>,
    /// Set to keep the restore handle here instead of ending the restore
    /// as soon as it is asked for.
    slow: Rc<Cell<bool>>,
    held: Rc<RefCell<Option<PlaceRestore>>>,
}

impl Views {
    const ID: &str = "com.example.timeline";

    fn trail() -> ContributionId {
        ExtensionId::new(Self::ID)
            .unwrap()
            .contribution("trail")
            .unwrap()
    }
}

impl Extension for Views {
    fn id(&self) -> ExtensionId {
        ExtensionId::new(Self::ID).unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        let blank = |_: RepositoryViewContext, _: &mut Window, cx: &mut App| {
            gpui::AnyView::from(cx.new(|_| Blank))
        };
        let (restored, gone) = (self.restored.clone(), self.gone.clone());
        let (slow, held) = (self.slow.clone(), self.held.clone());
        registrar
            .repository_view("plain", RepositoryViewDescriptor::new("Plain", "", blank))
            .repository_view(
                "trail",
                RepositoryViewDescriptor::new("Trail", "", blank).with_places(
                    PlaceHandler::new(move |_, place, restore, _, _| {
                        restored
                            .borrow_mut()
                            .push((place.key.to_string(), place.data::<u32>().copied()));
                        if slow.get() {
                            *held.borrow_mut() = Some(restore);
                        }
                    })
                    .with_availability(move |_, place, _| {
                        !gone.borrow().iter().any(|key| *key == place.key.as_ref())
                    }),
                ),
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
    let (_, view, cx) = open_window_with_views(cx, repo_count);
    (view, cx)
}

fn open_window_with_views(
    cx: &mut gpui::TestAppContext,
    repo_count: u64,
) -> (
    Views,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let views = Views::default();
    let registry = Registry::build(vec![Box::new(views.clone())]).unwrap();
    cx.update(|app| extension_host::install(registry, app));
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
    cx.update(|_, app| extension_host::window_opened(&view, app));
    settle(&view, cx);
    (views, view, cx)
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
        [ViewNavDir::Back, ViewNavDir::Forward].map(|dir| view.timeline_step(dir, app).is_some())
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

const TRAIL: usize = 1;

fn place(key: &'static str, number: u32) -> Place {
    Place::new(key, format!("Place {number}")).with_data(number)
}

/// The repository `repo` as an extension names it, with the window's host.
fn host_and_repository(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
) -> (WindowHost, RepositoryHandle) {
    cx.update(|_, app| {
        let view = view.read(app);
        let host = view.extension_window.as_ref().unwrap().host();
        let repo = view
            .state
            .repos
            .iter()
            .find(|candidate| candidate.id == RepoId(repo))
            .expect("the repository is open");
        let handle = extension_host::repository_handle(view.window_handle.window_id(), repo);
        (host, handle)
    })
}

/// The trail view says the user is at `place` in repository `repo`.
fn record_place(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    place: Place,
) {
    let (host, repository) = host_and_repository(view, cx, repo);
    cx.update(|_, app| {
        host.record_place(&repository, &Views::trail(), place, app)
            .unwrap()
    });
    settle(view, cx);
}

fn restored(views: &Views) -> Vec<Shown> {
    std::mem::take(&mut *views.restored.borrow_mut())
}

fn side_button(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    direction: gpui::NavigationDirection,
) {
    let inside = gpui::point(px(200.0), px(200.0));
    cx.simulate_mouse_down(
        inside,
        gpui::MouseButton::Navigate(direction),
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        inside,
        gpui::MouseButton::Navigate(direction),
        gpui::Modifiers::default(),
    );
    settle(view, cx);
}

/// A view's places are steps, and Back asks the view to show the place
/// before with the data it was recorded with. The mouse side buttons step
/// the same timeline.
#[gpui::test]
fn back_restores_an_extension_place_with_its_data(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_view(&view, cx, Some(TRAIL));
    record_place(&view, cx, 1, place("first", 1));
    record_place(&view, cx, 1, place("second", 2));
    assert_eq!(restored(&views), [], "recording asks nothing of the view");

    side_button(&view, cx, gpui::NavigationDirection::Back);
    assert_eq!(restored(&views), [("first".to_string(), Some(1))]);
    assert_eq!(shown(&view, cx).1, Some(TRAIL));

    side_button(&view, cx, gpui::NavigationDirection::Forward);
    assert_eq!(restored(&views), [("second".to_string(), Some(2))]);

    // The view's first place named the visit: one more Back is History.
    step(&view, cx, false);
    step(&view, cx, false);
    assert_eq!(shown(&view, cx).1, None);
    assert_eq!(can_step(&view, cx), [false, true]);
}

#[gpui::test]
fn back_passes_a_place_the_view_cannot_show(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_view(&view, cx, Some(TRAIL));
    for (key, number) in [("first", 1), ("second", 2), ("third", 3)] {
        record_place(&view, cx, 1, place(key, number));
    }
    views.gone.borrow_mut().push("second");

    step(&view, cx, false);
    assert_eq!(
        restored(&views),
        [("first".to_string(), Some(1))],
        "the place that is gone is passed"
    );
    step(&view, cx, true);
    assert_eq!(restored(&views), [("third".to_string(), Some(3))]);
}

/// A view that takes time to show a place, and lands beside it, records
/// where it landed without dropping what Forward leads to.
#[gpui::test]
fn places_recorded_during_a_restore_keep_forward(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_view(&view, cx, Some(TRAIL));
    for (key, number) in [("first", 1), ("second", 2), ("third", 3)] {
        record_place(&view, cx, 1, place(key, number));
    }

    views.slow.set(true);
    step(&view, cx, false);
    assert_eq!(restored(&views), [("second".to_string(), Some(2))]);
    record_place(&view, cx, 1, place("beside second", 22));
    assert_eq!(can_step(&view, cx), [true, true], "Forward is kept");

    // Once the restore ends, a place is a step again.
    views.held.borrow_mut().take();
    views.slow.set(false);
    step(&view, cx, true);
    assert_eq!(restored(&views), [("third".to_string(), Some(3))]);
    step(&view, cx, false);
    assert_eq!(
        restored(&views),
        [("beside second".to_string(), Some(22))],
        "the place the restore landed on took the entry"
    );
    record_place(&view, cx, 1, place("fourth", 4));
    assert_eq!(can_step(&view, cx), [true, false]);
}

/// An extension's navigate to a place is one step: the host selects the
/// view, asks it for the place and records it, whatever the view records
/// on its way there.
#[gpui::test]
fn navigating_to_a_place_is_one_step(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_commit(&view, cx, 1, "here");
    views.slow.set(true);
    let (host, repository) = host_and_repository(&view, cx, 1);
    cx.update(|_, app| {
        host.navigate(
            &repository,
            ViewTarget::Extension(Views::trail()),
            Some(place("pull", 7)),
            app,
        )
        .unwrap()
    });
    settle(&view, cx);
    assert_eq!(shown(&view, cx).1, Some(TRAIL));
    assert_eq!(restored(&views), [("pull".to_string(), Some(7))]);
    // The view shows its list while the pull request loads, then the pull
    // request, and only then ends the restore.
    record_place(&view, cx, 1, place("list", 0));
    record_place(&view, cx, 1, place("pull", 7));
    views.held.borrow_mut().take();
    views.slow.set(false);

    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, None, Some("here".into())));
    assert_eq!(can_step(&view, cx), [true, true]);
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).1, Some(TRAIL));
    assert_eq!(restored(&views), [("pull".to_string(), Some(7))]);
    assert_eq!(can_step(&view, cx), [true, false]);
}

/// A place recorded while its view is not what the window shows is no
/// step; it is where the view is when it is shown next.
#[gpui::test]
fn a_place_recorded_off_screen_is_only_remembered(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    record_place(&view, cx, 1, place("unseen", 1));
    record_place(&view, cx, 2, place("other tab", 2));
    assert_eq!(can_step(&view, cx), [false, false]);

    select_view(&view, cx, Some(TRAIL));
    select_view(&view, cx, None);
    step(&view, cx, false);
    assert_eq!(
        restored(&views),
        [("unseen".to_string(), Some(1))],
        "the view's tab was entered at the place it had recorded"
    );
}

fn rows(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    forward: bool,
) -> Vec<(String, String)> {
    cx.update(|_, app| {
        view.read(app)
            .navigation_rows(forward, app)
            .into_iter()
            .map(|row| (row.label.to_string(), row.context.to_string()))
            .collect()
    })
}

fn row(label: &str, context: &str) -> (String, String) {
    (label.to_string(), context.to_string())
}

fn listed_menu(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<(bool, usize)> {
    cx.update(
        |_, app| match test_support::popover_kind(view.read(app), app) {
            Some(PopoverKind::NavigationMenu { forward, rows }) => Some((forward, rows.len())),
            _ => None,
        },
    )
}

/// A window that has been to five places: the tip and a commit in the first
/// tab, then the tip of the second, its trail view, and a place in it.
fn window_with_places(
    cx: &mut gpui::TestAppContext,
) -> (
    Views,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    select_commit(&view, cx, 1, "0123456789abcdef");
    switch_tab(&view, cx, 2);
    select_view(&view, cx, Some(TRAIL));
    record_place(&view, cx, 2, place("first", 1));
    record_place(&view, cx, 2, place("second", 2));
    (views, view, cx)
}

/// The list names every place Back leads to, nearest first, with its
/// repository and view; a place that cannot be shown is left out.
#[gpui::test]
fn the_list_names_each_place_with_its_repository_and_view(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = window_with_places(cx);
    assert_eq!(
        rows(&view, cx, false),
        [
            row("Place 1", "nav-timeline-2 · Trail"),
            row("Working tree", "nav-timeline-2 · History"),
            row("01234567", "nav-timeline-1 · History"),
            row("Working tree", "nav-timeline-1 · History"),
        ]
    );
    assert_eq!(rows(&view, cx, true), []);

    views.gone.borrow_mut().push("first");
    assert_eq!(rows(&view, cx, false).len(), 3);
    assert_eq!(
        rows(&view, cx, false)[0],
        row("Working tree", "nav-timeline-2 · History")
    );
}

/// Choosing a far row goes straight there: the rows passed are ahead of it
/// afterwards.
#[gpui::test]
fn choosing_a_far_row_goes_to_that_place(cx: &mut gpui::TestAppContext) {
    let (_views, view, cx) = window_with_places(cx);
    let far = cx.update(|_, app| view.read(app).navigation_rows(false, app)[2].clone());
    assert_eq!(far.label.as_ref(), "01234567");

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.navigate_to_row(false, far.clone(), window, cx)
        })
    });
    settle(&view, cx);
    assert_eq!(shown(&view, cx), (1, None, Some("0123456789abcdef".into())));
    assert_eq!(rows(&view, cx, false).len(), 1);
    assert_eq!(rows(&view, cx, true).len(), 3);

    // The row is of a list that is no longer the timeline's: it does nothing.
    cx.update(|window, app| {
        view.update(app, |this, cx| this.navigate_to_row(false, far, window, cx))
    });
    settle(&view, cx);
    assert_eq!(shown(&view, cx), (1, None, Some("0123456789abcdef".into())));
}

/// Holding Back lists its places instead of going back; a short press
/// still goes back.
#[gpui::test]
fn holding_back_lists_its_places(cx: &mut gpui::TestAppContext) {
    let (_views, view, cx) = window_with_places(cx);
    let before = shown(&view, cx);
    let back = cx
        .debug_bounds("global_nav_back")
        .expect("Back is drawn")
        .center();

    cx.simulate_mouse_move(back, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(back, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(crate::kit::hold::HOLD_DELAY - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(listed_menu(&view, cx), None, "not held long enough yet");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(listed_menu(&view, cx), Some((false, 4)));

    cx.simulate_mouse_up(back, gpui::MouseButton::Left, gpui::Modifiers::default());
    settle(&view, cx);
    assert_eq!(shown(&view, cx), before, "the release is not a click");
}

#[gpui::test]
fn right_clicking_forward_lists_its_places(cx: &mut gpui::TestAppContext) {
    let (_views, view, cx) = window_with_places(cx);
    step(&view, cx, false);
    step(&view, cx, false);
    let forward = cx
        .debug_bounds("global_nav_forward")
        .expect("Forward is drawn")
        .center();

    cx.simulate_mouse_move(forward, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(
        forward,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        forward,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(listed_menu(&view, cx), Some((true, 2)));
}

/// A button that leads nowhere lists nothing.
#[gpui::test]
fn holding_a_button_that_leads_nowhere_opens_no_list(cx: &mut gpui::TestAppContext) {
    let (_views, view, cx) = window_with_places(cx);
    let forward = cx
        .debug_bounds("global_nav_forward")
        .expect("Forward is drawn")
        .center();
    cx.simulate_mouse_move(forward, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(forward, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.executor()
        .advance_clock(crate::kit::hold::HOLD_DELAY * 2);
    cx.run_until_parked();
    assert_eq!(listed_menu(&view, cx), None);
}

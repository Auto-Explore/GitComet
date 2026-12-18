//! Back and Forward across the window: repository tabs, their views and
//! each repository's own history are one timeline of places.

use super::*;
use crate::view::extension_host;
use crate::view::extension_panels::repo_key;
use crate::view::nav_timeline::{Destination, NavigationRow, VisitId};
use crate::view::panels::ContextMenuAction;
use crate::view::repository_views::RoutedArea;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use gitcomet_extension_api::*;
use gitcomet_state::model::ViewNavDir;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

mod filesystem;
mod history_visit_data;
mod input_order;
mod publication;
mod replacements;
mod reveal;

const STORE_WAIT: Duration = Duration::from_secs(10);

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().debug_selector(|| "timeline_plain".into())
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct ReviewPlace {
    key: &'static str,
    label: &'static str,
}

impl ReviewPlace {
    const fn new(key: &'static str, label: &'static str) -> Self {
        Self { key, label }
    }

    fn place(self) -> Place {
        Place::new(self.key, self.label).with_data(self)
    }
}

const QUEUE: ReviewPlace = ReviewPlace::new("queue", "Review queue");
const REVIEW: ReviewPlace = ReviewPlace::new("review/7", "Review #7");
const FILE: ReviewPlace =
    ReviewPlace::new("review/7/a1b2c3d4/src/lib.rs", "src/lib.rs at a1b2c3d4");
const DRAFT: ReviewPlace = ReviewPlace::new("draft/19", "Draft #19");
const REVIEWS: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Presentation {
    Live,
    Cached,
    Unavailable,
}
use Presentation::{Cached, Live, Unavailable};

impl Presentation {
    fn marker(self) -> &'static str {
        match self {
            Live => "timeline_live",
            Cached => "timeline_cached",
            Unavailable => "timeline_unavailable",
        }
    }
}

struct ReviewPane {
    views: Views,
    repo: RepositoryHandle,
}

impl gpui::Render for ReviewPane {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let (page, presentation) = self
            .views
            .0
            .borrow()
            .screens
            .get(&self.repo)
            .copied()
            .unwrap_or((QUEUE, Live));
        let title = match presentation {
            Live => page.label.to_owned(),
            Cached => format!("Cached {}", page.label),
            Unavailable => format!("{} is unavailable", page.label),
        };
        div()
            .size_full()
            .debug_selector(move || page.key.into())
            .child(
                div()
                    .debug_selector(move || presentation.marker().into())
                    .child(title),
            )
    }
}

#[derive(Default)]
struct ReviewFixture {
    screens: HashMap<RepositoryHandle, (ReviewPlace, Presentation)>,
    responses: HashMap<(RepoId, ReviewPlace), Response>,
    file_load: Option<(RepoId, LocalBoxFuture<'static, ()>)>,
    requests: Vec<(RepoId, ReviewPlace)>,
    displayed: Vec<(RepoId, ReviewPlace)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Response {
    Show(Presentation),
    Decline,
    Hidden,
}
use Response::{Decline, Hidden, Show};

#[derive(Clone, Default)]
struct Views(Rc<RefCell<ReviewFixture>>);

struct FileLoad {
    review: oneshot::Sender<()>,
    prepared: Rc<Cell<Option<ReviewPlace>>>,
    file: oneshot::Sender<()>,
}

impl Views {
    fn reviews() -> ContributionId {
        ExtensionId::new("com.example.timeline")
            .unwrap()
            .contribution("reviews")
            .unwrap()
    }

    fn show(
        &self,
        repo: &RepositoryHandle,
        page: ReviewPlace,
        presentation: Presentation,
        window: &mut Window,
    ) {
        self.0
            .borrow_mut()
            .screens
            .insert(repo.clone(), (page, presentation));
        window.refresh();
    }

    fn stage_file_load(&self, repo: u64) -> FileLoad {
        let (review, review_result) = oneshot::channel();
        let (file, file_result) = oneshot::channel();
        let prepared = Rc::new(Cell::new(None));
        let loaded = prepared.clone();
        self.0.borrow_mut().file_load = Some((
            RepoId(repo),
            Box::pin(async move {
                review_result.await.expect("review metadata delivered");
                loaded.set(Some(REVIEW));
                file_result.await.expect("revision file delivered");
                loaded.set(Some(FILE));
            }),
        ));
        FileLoad {
            review,
            prepared,
            file,
        }
    }

    fn prepare(
        &self,
        repository: RepositoryHandle,
        place: &Place,
        restore: PlaceRestore,
        cx: &mut App,
    ) {
        let repo = repository.repo_id();
        let page = *place
            .data::<ReviewPlace>()
            .expect("recorded review destination");
        assert_eq!(place.key.as_ref(), page.key);
        let load = {
            let mut fixture = self.0.borrow_mut();
            fixture.requests.push((repo, page));
            fixture
                .file_load
                .take_if(|(owner, _)| *owner == repo && page == FILE)
        };
        let views = self.clone();
        let finish = move || {
            let response = views
                .0
                .borrow()
                .responses
                .get(&(repo, page))
                .copied()
                .unwrap_or(Show(Live));
            match response {
                Show(presentation) => restore.show(move |window, _| {
                    views.0.borrow_mut().displayed.push((repo, page));
                    views.show(&repository, page, presentation, window);
                }),
                Decline => restore.decline(),
                Hidden => panic!("a place excluded by its availability hint was requested"),
            }
        };
        if let Some((_, load)) = load {
            cx.spawn(async move |_| {
                load.await;
                finish();
            })
            .detach();
        } else {
            finish();
        }
    }

    fn respond(&self, repo: u64, page: ReviewPlace, response: Response) {
        self.0
            .borrow_mut()
            .responses
            .insert((RepoId(repo), page), response);
    }
}

impl Extension for Views {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.timeline").unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        let blank = |_: RepositoryViewContext, _: &mut Window, cx: &mut App| {
            gpui::AnyView::from(cx.new(|_| Blank))
        };
        let build = self.clone();
        let prepare = self.clone();
        let availability = self.clone();
        registrar
            .repository_view("plain", RepositoryViewDescriptor::new("Plain", "", blank))
            .repository_view(
                "reviews",
                RepositoryViewDescriptor::new("Reviews", "", move |context, _, cx| {
                    cx.new(|_| ReviewPane {
                        repo: context.repository,
                        views: build.clone(),
                    })
                    .into()
                })
                .with_places(
                    PlaceHandler::new(move |context, place, restore, _, cx| {
                        prepare.prepare(context.repository, place, restore, cx);
                    })
                    .with_availability(move |context, place, _| {
                        let page = *place
                            .data::<ReviewPlace>()
                            .expect("recorded review destination");
                        availability
                            .0
                            .borrow()
                            .responses
                            .get(&(context.repository.repo_id(), page))
                            != Some(&Hidden)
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
    // The store keeps the two most recently used inactive tabs warm. A never-used tab is parked.
    repo.last_active_at = Some(std::time::UNIX_EPOCH);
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
    let (view, cx) = open_window_with_extensions(cx, repo_count, vec![Box::new(views.clone())]);
    (views, view, cx)
}

fn open_window_with_extensions(
    cx: &mut gpui::TestAppContext,
    repo_count: u64,
    extensions: Vec<Box<dyn Extension>>,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let registry = Registry::build(extensions).unwrap();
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
    (view, cx)
}

fn reduced(store: &AppStore) -> u64 {
    store
        .barrier_for_test()
        .recv_timeout(STORE_WAIT)
        .expect("store worker reduced queued commands")
}

fn settle(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    let store = cx.update(|_, app| view.read(app).store.clone());
    let deadline = Instant::now() + STORE_WAIT;
    loop {
        cx.run_until_parked();
        let publication = reduced(&store);
        sync_view_snapshot(cx, view);
        cx.run_until_parked();
        if reduced(&store) == publication {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "navigation still publishing after {publication}"
        );
    }
    test_support::redraw(cx);
}

fn ready_store(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    active: u64,
) -> Arc<AppStore> {
    let store = cx.update(|_, app| view.read(app).store.clone());
    reduced(&store);
    let state = store.snapshot();
    assert_eq!(state.active_repo, Some(RepoId(active)));
    for repo in &state.repos {
        assert!(
            matches!(repo.open, Loadable::Ready(())),
            "repository {:?} is {:?}",
            repo.id,
            repo.open
        );
        assert!(
            store
                .attached_repository(repo.id, repo.lifetime())
                .is_some(),
            "missing attached backend for {:?}, parked = {}",
            repo.id,
            repo.is_backend_parked()
        );
    }
    store
}

fn dispatch(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, msg: Msg) {
    cx.update(|_, app| view.read(app).store.dispatch(msg));
    settle(view, cx);
}

fn switch_tab(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, repo: u64) {
    dispatch(view, cx, activate(repo));
}

fn activate(repo: u64) -> Msg {
    Msg::SetActiveRepo {
        repo_id: RepoId(repo),
    }
}

fn select(repo: u64, commit: &str) -> Msg {
    Msg::SelectCommit {
        request_id: None,
        repo_id: RepoId(repo),
        commit_id: CommitId(commit.into()),
    }
}

/// A Ctrl- or Cmd-click on `commit`'s row, which rewrites the step in place.
fn toggle(repo: u64, commit: &str) -> Msg {
    Msg::SelectCommitMulti {
        request_id: None,
        repo_id: RepoId(repo),
        commit_id: CommitId(commit.into()),
        mode: gitcomet_state::msg::CommitSelectMode::Toggle,
        clicked_index: None,
        visible_order: None,
    }
}

fn select_commit(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    commit: &str,
) {
    dispatch(view, cx, select(repo, commit));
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

fn cursor(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> VisitId {
    cx.update(|_, app| {
        let root = view.read(app);
        assert_eq!(
            root.repositories.navigation.timeline.current(),
            root.shown_place().as_ref(),
            "cursor and visible destination"
        );
        root.repositories
            .navigation
            .timeline
            .current_id()
            .expect("a committed visit")
    })
}

fn assert_history(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    commit: Option<&str>,
) -> VisitId {
    assert_eq!(shown(view, cx), (repo, None, commit.map(str::to_owned)));
    let selector = cx.update(|_, app| {
        if view
            .read(app)
            .active_repo()
            .unwrap()
            .diff_state
            .diff_target
            .is_some()
        {
            "diff_file_header"
        } else {
            "history_mode_header"
        }
    });
    assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    cursor(view, cx)
}

fn assert_review(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    page: ReviewPlace,
    presentation: Presentation,
) -> VisitId {
    assert!(cx.debug_bounds(page.key).is_some(), "{page:?} is drawn");
    assert!(
        cx.debug_bounds(presentation.marker()).is_some(),
        "{presentation:?} is drawn"
    );
    cx.update(|_, app| {
        let root = view.read(app);
        let active = root.active_repo().unwrap();
        assert_eq!(active.id, RepoId(repo));
        let entry = root.repositories.navigation.timeline.current().unwrap();
        assert!(
            matches!(&entry.destination,
                Destination::View { id, place: Some(place) }
                if *id == Views::reviews() && place.key.as_ref() == page.key
            ),
            "cursor {entry:?} should identify {page:?}"
        );
    });
    cursor(view, cx)
}

#[gpui::test]
fn navigation_buttons_explain_the_ends_of_the_timeline(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::hover_tooltip;

    let (view, cx) = open_window(cx, 2);
    assert_eq!(
        hover_tooltip(cx, "global_nav_back").as_deref(),
        Some("There is no earlier location in your navigation history.")
    );
    switch_tab(&view, cx, 2);
    assert_eq!(
        hover_tooltip(cx, "global_nav_forward").as_deref(),
        Some("There is no later location in your navigation history.")
    );
    assert!(
        hover_tooltip(cx, "global_nav_back").is_some_and(|text| text.starts_with("Navigate Back"))
    );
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
    assert!(cx.debug_bounds("timeline_plain").is_some());
    let plain = cursor(&view, cx);
    select_view(&view, cx, Some(0));
    assert_eq!(cursor(&view, cx), plain);

    step(&view, cx, false);
    assert_eq!(
        shown(&view, cx),
        (1, None, Some("shown".into())),
        "Back returns to History as it was left"
    );
    step(&view, cx, true);
    assert_eq!(shown(&view, cx).1, Some(0));
    assert_eq!(cursor(&view, cx), plain);

    // The view is the place its tab was left on, and comes back with it.
    switch_tab(&view, cx, 2);
    assert_eq!(shown(&view, cx), (2, None, None));
    step(&view, cx, false);
    assert_eq!(shown(&view, cx), (1, Some(0), Some("shown".into())));
    assert_eq!(cursor(&view, cx), plain);
}

#[gpui::test]
fn history_restores_the_exact_file_and_commit_across_manual_tab_visits(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "reviewed");
    let commit = cursor(&view, cx);
    let target = DiffTarget::commit(CommitId("revision".into()), "src/old.rs".into());
    dispatch(
        &view,
        cx,
        Msg::OpenFileContent {
            repo_id: RepoId(1),
            source: gitcomet_core::domain::FileSource::Commit(CommitId("revision".into())),
            path: "src/old.rs".into(),
        },
    );
    let file = cursor(&view, cx);
    let assert_file = |cx: &mut gpui::VisualTestContext| {
        assert_history(&view, cx, 1, Some("reviewed"));
        cx.update(|_, app| {
            let repo = view.read(app).active_repo().unwrap();
            assert_eq!(repo.diff_state.diff_target.as_ref(), Some(&target));
            assert!(repo.diff_state.content_preview);
        });
        assert_eq!(cursor(&view, cx), file);
    };
    assert_file(cx);

    switch_tab(&view, cx, 2);
    let other_tip = cursor(&view, cx);
    select_commit(&view, cx, 2, "other");
    let other_commit = cursor(&view, cx);
    switch_tab(&view, cx, 1);
    let manual = assert_history(&view, cx, 1, None);
    assert_ne!(manual, file);

    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 2, Some("other")), other_commit);
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 2, None), other_tip);
    step(&view, cx, false);
    assert_file(cx);
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 1, Some("reviewed")), commit);
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .active_repo()
                .unwrap()
                .diff_state
                .diff_target
                .is_none()
        )
    });
    step(&view, cx, true);
    assert_file(cx);
    for (repo, selected, visit) in [
        (2, None, other_tip),
        (2, Some("other"), other_commit),
        (1, None, manual),
    ] {
        step(&view, cx, true);
        assert_eq!(assert_history(&view, cx, repo, selected), visit);
    }
}

#[gpui::test]
fn branching_discards_forward_visits_even_after_manually_reentering_their_tab(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "base");
    let base = cursor(&view, cx);
    switch_tab(&view, cx, 2);
    select_commit(&view, cx, 2, "discarded");
    step(&view, cx, false);
    step(&view, cx, false);
    assert_eq!(cursor(&view, cx), base);
    assert_eq!(rows(&view, cx, true).len(), 2);

    select_view(&view, cx, Some(0));
    let branch = cursor(&view, cx);
    assert_eq!(can_step(&view, cx), [true, false]);
    switch_tab(&view, cx, 2);
    let tip = assert_history(&view, cx, 2, None);
    assert_eq!(
        rows(&view, cx, false),
        [
            row("Plain", "nav-timeline-1 · Plain"),
            row("base", "nav-timeline-1"),
            row("Working tree", "nav-timeline-1"),
        ]
    );
    step(&view, cx, false);
    assert!(cx.debug_bounds("timeline_plain").is_some());
    assert_eq!(cursor(&view, cx), branch);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("base"));
    assert_eq!(
        rows(&view, cx, true),
        [
            row("Plain", "nav-timeline-1 · Plain"),
            row("Working tree", "nav-timeline-2"),
        ]
    );
    step(&view, cx, true);
    step(&view, cx, true);
    assert_eq!(assert_history(&view, cx, 2, None), tip);
    assert_eq!(can_step(&view, cx), [true, false]);
}

#[gpui::test]
fn coalesced_store_publications_preserve_the_order_of_history_and_tab_visits(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    let store = ready_store(&view, cx, 1);
    let origin = cursor(&view, cx);
    cx.update(|_, app| {
        for msg in [
            select(1, "first"),
            select(1, "second"),
            activate(2),
            select(2, "third"),
            activate(1),
            select(1, "fourth"),
        ] {
            store.dispatch(msg);
        }
        reduced(&store);
        let state = store.snapshot();
        assert_eq!(state.active_repo, Some(RepoId(1)));
        assert_eq!(
            state.repos[0].history_state.selected_commit,
            Some(CommitId("fourth".into()))
        );
        assert_eq!(
            state.repos[1].history_state.selected_commit,
            Some(CommitId("third".into()))
        );
        assert_eq!(
            view.read(app).repositories.navigation.timeline.current_id(),
            Some(origin)
        );
        assert!(
            view.read(app)
                .active_repo()
                .unwrap()
                .history_state
                .selected_commit
                .is_none()
        );
    });
    settle(&view, cx);
    assert_history(&view, cx, 1, Some("fourth"));

    let path = [
        (1, None),
        (1, Some("first")),
        (1, Some("second")),
        (2, None),
        (2, Some("third")),
        (1, None),
        (1, Some("fourth")),
    ];
    let mut visits = vec![cursor(&view, cx)];
    for &(repo, selected) in path[..path.len() - 1].iter().rev() {
        step(&view, cx, false);
        visits.push(assert_history(&view, cx, repo, selected));
    }
    assert_eq!(visits.last(), Some(&origin));
    assert_eq!(can_step(&view, cx), [false, true]);
    for (&(repo, selected), visit) in path[1..].iter().zip(visits.iter().rev().skip(1)) {
        step(&view, cx, true);
        assert_eq!(assert_history(&view, cx, repo, selected), *visit);
    }
    assert_eq!(can_step(&view, cx), [true, false]);
}

#[gpui::test]
fn back_before_publication_seeks_the_first_of_two_reduced_commits(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    let origin = assert_history(&view, cx, 1, None);
    cx.update(|window, app| {
        store.dispatch(select(1, "first"));
        store.dispatch(select(1, "second"));
        reduced(&store);
        assert_eq!(
            store.snapshot().repos[0].history_state.selected_commit,
            Some(CommitId("second".into()))
        );
        view.update(app, |root, cx| {
            assert!(
                root.active_repo()
                    .unwrap()
                    .history_state
                    .selected_commit
                    .is_none()
            );
            assert_eq!(
                root.repositories.navigation.timeline.current_id(),
                Some(origin)
            );
            root.step_timeline(ViewNavDir::Back, window, cx);
        });
    });
    settle(&view, cx);
    let first = assert_history(&view, cx, 1, Some("first"));
    assert_ne!(first, origin);
    assert_eq!(can_step(&view, cx), [true, true]);
    step(&view, cx, true);
    assert_history(&view, cx, 1, Some("second"));
    assert_eq!(can_step(&view, cx), [true, false]);
}

#[gpui::test]
fn rapid_back_and_forward_between_repositories_before_a_store_publication_land_at_the_origin(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 2);
    select_commit(&view, cx, 1, "left");
    switch_tab(&view, cx, 2);
    let origin = cursor(&view, cx);
    let before = rows(&view, cx, false);
    let store = ready_store(&view, cx, 2);
    cx.update(|window, app| {
        view.update(app, |root, cx| {
            root.step_timeline(ViewNavDir::Back, window, cx);
            reduced(&store);
            assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
            assert_eq!(root.active_repo().unwrap().id, RepoId(2));
            assert_eq!(
                root.repositories.navigation.timeline.current_id(),
                Some(origin)
            );
            root.step_timeline(ViewNavDir::Forward, window, cx);
        });
    });
    settle(&view, cx);
    ready_store(&view, cx, 2);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    assert_eq!(rows(&view, cx, false), before);
    assert_eq!(can_step(&view, cx), [true, false]);

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("left"));
    step(&view, cx, true);
    assert_eq!(cursor(&view, cx), origin);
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

#[gpui::test]
fn an_extension_reveal_resolved_after_the_tab_switch_is_one_visit(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    let store = ready_store(&view, cx, 1);
    let mut state = (*store.snapshot()).clone();
    // The test delivers the target's lookup result after the activation is acknowledged.
    state.repos.push(ready_repo(2));
    store.replace_snapshot_for_test(Arc::new(state));
    settle(&view, cx);

    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, REVIEW);
    let origin = assert_review(&view, cx, 1, REVIEW, Live);
    let before = store.snapshot().nav_ack;
    let (host, target) = host_and_repository(&view, cx, 2);
    assert!(
        store
            .attached_repository(target.repo_id(), target.lifetime())
            .is_none()
    );
    let reference = CommitId("abc1234".into());
    let full = "abc1234567890123456789012345678901234567";
    cx.update(|_, app| host.reveal_commit(&target, &reference, app).unwrap());
    settle(&view, cx);
    let waiting = store.snapshot();
    assert_eq!(waiting.active_repo, Some(target.repo_id()));
    assert!(
        waiting.nav_ack > before,
        "the initial navigation was acknowledged"
    );
    let history = &waiting.repos[1].history_state;
    assert_eq!(history.reveal_target.as_ref(), Some(&reference));
    assert!(history.selected_commit.is_none());

    test_support::install_working_tree_repositories(&store);
    dispatch(
        &view,
        cx,
        Msg::Internal(gitcomet_state::msg::InternalMsg::CommitRevealResolved {
            repo_id: target.repo_id(),
            reference,
            result: Ok(gitcomet_core::domain::CommitDetails {
                id: CommitId(full.into()),
                message: "Resolved review".into(),
                author_name: "Test".into(),
                author_email: "test@example.invalid".into(),
                authored_at_unix: 0,
                committed_at: String::new(),
                committed_at_unix: 0,
                parent_ids: vec![],
                files: vec![],
            }),
        }),
    );
    let resolved = assert_history(&view, cx, 2, Some(full));
    step(&view, cx, false);
    assert_eq!(assert_review(&view, cx, 1, REVIEW, Live), origin);
    step(&view, cx, true);
    assert_eq!(assert_history(&view, cx, 2, Some(full)), resolved);
    assert_eq!(can_step(&view, cx), [true, false]);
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
                view.repositories.navigation.timeline.current().cloned(),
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

impl Views {
    fn visit(
        &self,
        view: &gpui::Entity<GitCometView>,
        cx: &mut gpui::VisualTestContext,
        repo: u64,
        page: ReviewPlace,
    ) {
        let (host, repository) = host_and_repository(view, cx, repo);
        cx.update(|window, app| {
            self.show(&repository, page, Live, window);
            host.record_place(&repository, &Self::reviews(), page.place(), app)
                .unwrap();
        });
        settle(view, cx);
    }

    fn enter_queue(
        &self,
        view: &gpui::Entity<GitCometView>,
        cx: &mut gpui::VisualTestContext,
        repo: u64,
    ) {
        select_view(view, cx, Some(REVIEWS));
        let unnamed = cursor(view, cx);
        let (host, repository) = host_and_repository(view, cx, repo);
        cx.update(|window, app| {
            self.show(&repository, QUEUE, Live, window);
            host.update_place(&repository, &Self::reviews(), QUEUE.place(), app)
                .unwrap();
        });
        settle(view, cx);
        assert_eq!(
            cursor(view, cx),
            unnamed,
            "naming the queue keeps the visit"
        );
        assert_review(view, cx, repo, QUEUE, Live);
    }

    fn requests(&self) -> Vec<(RepoId, ReviewPlace)> {
        std::mem::take(&mut self.0.borrow_mut().requests)
    }

    fn displayed(&self) -> Vec<(RepoId, ReviewPlace)> {
        std::mem::take(&mut self.0.borrow_mut().displayed)
    }
}

fn places_changed(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext, repo: u64) {
    let (host, repository) = host_and_repository(view, cx, repo);
    cx.update(|_, app| {
        host.places_changed(&repository, &Views::reviews(), app)
            .unwrap()
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn navigate(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: u64,
    page: ReviewPlace,
) {
    let (host, repository) = host_and_repository(view, cx, repo);
    cx.update(|_, app| {
        host.navigate(
            &repository,
            ViewTarget::Extension(Views::reviews()),
            Some(page.place()),
            app,
        )
        .unwrap()
    });
}

fn side_button(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    direction: gpui::NavigationDirection,
    inside: gpui::Point<gpui::Pixels>,
) {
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

#[gpui::test]
fn the_first_deliberate_detail_appends_and_an_unnamed_visit_stops_being_replayable(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_view(&view, cx, Some(REVIEWS));
    let unnamed = cursor(&view, cx);
    select_view(&view, cx, None);
    assert_eq!(
        rows(&view, cx, false)[0],
        row("Reviews", "nav-timeline-1 · Reviews")
    );
    step(&view, cx, false);
    assert_eq!(cursor(&view, cx), unnamed);
    views.visit(&view, cx, 1, REVIEW);
    assert_ne!(cursor(&view, cx), unnamed);
    assert_review(&view, cx, 1, REVIEW, Live);
    assert_eq!(
        rows(&view, cx, false),
        [row("Working tree", "nav-timeline-1")]
    );
    step(&view, cx, false);
    assert_history(&view, cx, 1, None);
    assert_eq!(
        rows(&view, cx, true),
        [row("Review #7", "nav-timeline-1 · Reviews")]
    );
}

#[gpui::test]
fn mouse_navigation_shows_the_queue_cached_review_and_unavailable_revision_file(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    views.enter_queue(&view, cx, 1);
    let queue = cursor(&view, cx);
    views.visit(&view, cx, 1, REVIEW);
    let review = cursor(&view, cx);
    views.visit(&view, cx, 1, FILE);
    let file = cursor(&view, cx);
    assert!(views.requests().is_empty());
    views.respond(1, REVIEW, Show(Cached));
    views.respond(1, FILE, Show(Unavailable));

    use gpui::NavigationDirection::{Back, Forward};
    let header = cx.debug_bounds("sidebar_sticky_header_0").unwrap();
    for inside in [
        header.center(),
        gpui::point(px(200.0), px(200.0)),
        gpui::point(px(500.0), px(200.0)),
    ] {
        for (direction, page, presentation, visit) in [
            (Back, REVIEW, Cached, review),
            (Back, QUEUE, Live, queue),
            (Forward, REVIEW, Cached, review),
            (Forward, FILE, Unavailable, file),
        ] {
            side_button(&view, cx, direction, inside);
            assert_eq!(assert_review(&view, cx, 1, page, presentation), visit);
            assert_eq!(views.displayed(), [(RepoId(1), page)]);
        }
    }
    assert_eq!(can_step(&view, cx), [true, false]);
}

#[gpui::test]
fn a_direct_jump_keeps_history_visible_through_both_stages_and_adds_one_visit(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    select_commit(&view, cx, 1, "origin");
    let origin = cursor(&view, cx);
    let load = views.stage_file_load(2);
    let store = ready_store(&view, cx, 1);
    navigate(&view, cx, 2, FILE);
    settle(&view, cx);
    assert_eq!(views.requests(), [(RepoId(2), FILE)]);
    assert_eq!(assert_history(&view, cx, 1, Some("origin")), origin);

    load.review.send(()).unwrap();
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(load.prepared.get(), Some(REVIEW));
    assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
    assert_eq!(assert_history(&view, cx, 1, Some("origin")), origin);
    assert!(views.displayed().is_empty());

    load.file.send(()).unwrap();
    settle(&view, cx);
    assert_eq!(load.prepared.get(), Some(FILE));
    let file = assert_review(&view, cx, 2, FILE, Live);
    assert_eq!(views.displayed(), [(RepoId(2), FILE)]);
    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 1, Some("origin")), origin);
    step(&view, cx, true);
    assert_eq!(assert_review(&view, cx, 2, FILE, Live), file);
    assert_eq!(can_step(&view, cx), [true, false]);
}

#[gpui::test]
fn forward_during_a_cross_tab_back_discards_the_late_file_presentation(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, FILE);
    switch_tab(&view, cx, 2);
    let origin = cursor(&view, cx);
    let load = views.stage_file_load(1);
    ready_store(&view, cx, 2);

    cx.update(|_, app| view.update(app, |root, cx| root.dispatch_global_nav(false, cx)));
    cx.run_until_parked();
    assert_eq!(views.requests(), [(RepoId(1), FILE)]);
    load.review.send(()).unwrap();
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(load.prepared.get(), Some(REVIEW));
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    assert!(
        can_step(&view, cx)[1],
        "Forward can reverse the pending Back"
    );

    cx.update(|_, app| view.update(app, |root, cx| root.dispatch_global_nav(true, cx)));
    load.file.send(()).unwrap();
    settle(&view, cx);
    assert_eq!(load.prepared.get(), Some(FILE));
    ready_store(&view, cx, 2);
    assert_eq!(assert_history(&view, cx, 2, None), origin);
    assert!(
        views.displayed().is_empty(),
        "the superseded show closure ran"
    );
    assert_eq!(can_step(&view, cx), [true, false]);

    step(&view, cx, false);
    assert_review(&view, cx, 1, FILE, Live);
    assert_eq!(views.displayed(), [(RepoId(1), FILE)]);
}

#[gpui::test]
fn closing_the_repository_preparing_back_continues_to_the_next_open_visit(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 3);
    select_commit(&view, cx, 1, "older");
    let older = cursor(&view, cx);
    switch_tab(&view, cx, 2);
    views.enter_queue(&view, cx, 2);
    views.visit(&view, cx, 2, FILE);
    switch_tab(&view, cx, 3);
    let origin = cursor(&view, cx);
    let load = views.stage_file_load(2);
    let store = ready_store(&view, cx, 3);

    cx.update(|_, app| view.update(app, |root, cx| root.dispatch_global_nav(false, cx)));
    load.review.send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(load.prepared.get(), Some(REVIEW));
    assert_eq!(views.requests(), [(RepoId(2), FILE)]);
    assert_eq!(assert_history(&view, cx, 3, None), origin);
    store.dispatch(Msg::CloseRepo { repo_id: RepoId(2) });
    settle(&view, cx);
    assert_eq!(assert_history(&view, cx, 1, Some("older")), older);
    assert!(
        store
            .snapshot()
            .repos
            .iter()
            .all(|repo| repo.id != RepoId(2))
    );

    load.file.send(()).unwrap();
    settle(&view, cx);
    assert_eq!(load.prepared.get(), Some(FILE));
    assert!(views.displayed().is_empty());
    assert_eq!(assert_history(&view, cx, 1, Some("older")), older);
    step(&view, cx, true);
    assert_eq!(assert_history(&view, cx, 3, None), origin);
}

#[gpui::test]
fn coalesced_close_and_reopen_of_the_same_tab_resets_its_view_and_place(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    switch_tab(&view, cx, 2);
    switch_tab(&view, cx, 1);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, FILE);
    let before = assert_review(&view, cx, 1, FILE, Live);
    let (host, old) = host_and_repository(&view, cx, 1);
    let store = ready_store(&view, cx, 1);
    cx.update(|_, app| {
        store.dispatch(Msg::CloseRepo { repo_id: RepoId(1) });
        reduced(&store);
        let mut state = (*store.snapshot()).clone();
        assert!(state.repos.iter().all(|repo| repo.id != old.repo_id()));
        let reopened = ready_repo(1);
        assert_eq!(old.workdir(), reopened.spec.workdir);
        assert_ne!(old.lifetime(), reopened.lifetime());
        state.repos.insert(0, reopened);
        store.replace_snapshot_for_test(Arc::new(state));
        test_support::install_working_tree_repositories(&store);
        store.dispatch(activate(1));
        reduced(&store);
        assert_eq!(store.snapshot().active_repo, Some(RepoId(1)));
        assert_eq!(
            view.read(app).active_repo().unwrap().lifetime(),
            old.lifetime()
        );
        assert_eq!(
            view.read(app).repositories.navigation.timeline.current_id(),
            Some(before)
        );
    });
    settle(&view, cx);
    assert_history(&view, cx, 1, None);
    assert_eq!(
        rows(&view, cx, false),
        [row("Working tree", "nav-timeline-2")]
    );
    cx.update(|_, app| {
        assert_eq!(
            host.record_place(&old, &Views::reviews(), FILE.place(), app),
            Err(HostError::RepositoryClosed)
        )
    });

    select_view(&view, cx, Some(REVIEWS));
    assert!(cx.debug_bounds(QUEUE.key).is_some());
    cx.update(|_, app| {
        let root = view.read(app);
        assert!(matches!(
            &root
                .repositories
                .navigation
                .timeline
                .current()
                .unwrap()
                .destination,
            Destination::View { place: None, .. }
        ));
    });
    cursor(&view, cx);
    assert!(views.requests().is_empty());
}

#[gpui::test]
fn a_new_owner_visit_supersedes_a_replay_preparing_in_the_visible_view(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, FILE);
    views.visit(&view, cx, 1, DRAFT);
    select_view(&view, cx, Some(0));
    step(&view, cx, false);
    let origin = assert_review(&view, cx, 1, DRAFT, Live);
    assert_eq!(views.displayed(), [(RepoId(1), DRAFT)]);
    let load = views.stage_file_load(1);
    cx.update(|_, app| view.update(app, |root, cx| root.dispatch_global_nav(false, cx)));
    load.review.send(()).unwrap();
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(load.prepared.get(), Some(REVIEW));
    assert_eq!(assert_review(&view, cx, 1, DRAFT, Live), origin);
    views.visit(&view, cx, 1, REVIEW);
    let branch = cursor(&view, cx);
    load.file.send(()).unwrap();
    settle(&view, cx);
    assert_eq!(load.prepared.get(), Some(FILE));
    assert_eq!(assert_review(&view, cx, 1, REVIEW, Live), branch);
    assert!(views.displayed().is_empty());
    assert_eq!(can_step(&view, cx), [true, false]);
    step(&view, cx, false);
    assert_eq!(assert_review(&view, cx, 1, DRAFT, Live), origin);
}

#[gpui::test]
fn each_direction_retries_declined_drafts_in_order_without_showing_them(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    let other = ReviewPlace::new("draft/20", "Draft #20");
    views.enter_queue(&view, cx, 1);
    for page in [REVIEW, DRAFT, other, FILE] {
        views.visit(&view, cx, 1, page);
    }
    views.respond(1, DRAFT, Decline);
    views.respond(1, other, Decline);
    step(&view, cx, false);
    assert_review(&view, cx, 1, REVIEW, Live);
    assert_eq!(
        views.requests(),
        [(RepoId(1), other), (RepoId(1), DRAFT), (RepoId(1), REVIEW)]
    );
    assert_eq!(views.displayed(), [(RepoId(1), REVIEW)]);

    places_changed(&view, cx, 1);
    step(&view, cx, true);
    assert_review(&view, cx, 1, FILE, Live);
    assert_eq!(
        views.requests(),
        [(RepoId(1), DRAFT), (RepoId(1), other), (RepoId(1), FILE)]
    );
    assert_eq!(views.displayed(), [(RepoId(1), FILE)]);
}

#[gpui::test]
fn all_forward_candidates_decline_and_an_owner_change_enables_the_button_again(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    views.enter_queue(&view, cx, 1);
    let origin = cursor(&view, cx);
    for page in [DRAFT, FILE] {
        views.visit(&view, cx, 1, page);
    }
    step(&view, cx, false);
    step(&view, cx, false);
    assert_eq!(views.requests(), [(RepoId(1), DRAFT), (RepoId(1), QUEUE)]);
    assert_eq!(views.displayed(), [(RepoId(1), DRAFT), (RepoId(1), QUEUE)]);
    views.respond(1, DRAFT, Decline);
    views.respond(1, FILE, Decline);

    step(&view, cx, true);
    assert_eq!(assert_review(&view, cx, 1, QUEUE, Live), origin);
    assert_eq!(views.requests(), [(RepoId(1), DRAFT), (RepoId(1), FILE)]);
    assert!(views.displayed().is_empty());
    assert_eq!(can_step(&view, cx), [true, false]);

    views.respond(1, FILE, Show(Cached));
    views.respond(1, DRAFT, Hidden);
    places_changed(&view, cx, 2);
    assert!(
        rows(&view, cx, true).is_empty(),
        "another repository's notification preserves the declines"
    );
    places_changed(&view, cx, 1);
    assert_eq!(
        rows(&view, cx, true),
        [row("src/lib.rs at a1b2c3d4", "nav-timeline-1 · Reviews")]
    );
    click_debug_selector(cx, "global_nav_forward");
    settle(&view, cx);
    assert_review(&view, cx, 1, FILE, Cached);
    assert_eq!(views.requests(), [(RepoId(1), FILE)]);
}

#[gpui::test]
fn explicitly_navigating_to_a_declined_draft_keeps_the_origin_and_forward_visit(
    cx: &mut gpui::TestAppContext,
) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    select_commit(&view, cx, 1, "origin");
    let origin = cursor(&view, cx);
    select_view(&view, cx, Some(0));
    step(&view, cx, false);
    let ahead = rows(&view, cx, true);
    views.respond(1, DRAFT, Decline);

    navigate(&view, cx, 1, DRAFT);
    settle(&view, cx);
    assert_eq!(views.requests(), [(RepoId(1), DRAFT)]);
    assert!(views.displayed().is_empty());
    assert_eq!(assert_history(&view, cx, 1, Some("origin")), origin);
    assert_eq!(rows(&view, cx, true), ahead);
    step(&view, cx, true);
    assert!(cx.debug_bounds("timeline_plain").is_some());
    cursor(&view, cx);
}

#[gpui::test]
fn a_place_recorded_off_screen_is_remembered_for_its_repository(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 2);
    let origin = cursor(&view, cx);
    views.visit(&view, cx, 1, REVIEW);
    views.visit(&view, cx, 2, DRAFT);
    assert_eq!(cursor(&view, cx), origin);
    assert_eq!(can_step(&view, cx), [false, false]);
    select_view(&view, cx, Some(REVIEWS));
    assert_review(&view, cx, 1, REVIEW, Live);
    select_view(&view, cx, None);
    step(&view, cx, false);
    assert_review(&view, cx, 1, REVIEW, Live);
    assert_eq!(views.displayed(), [(RepoId(1), REVIEW)]);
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

fn menu_rows(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    forward: bool,
) -> Vec<NavigationRow> {
    let button = if forward {
        "global_nav_forward"
    } else {
        "global_nav_back"
    };
    open_repo_tab_context_menu(cx, button);
    cx.run_until_parked();
    cx.update(
        |_, app| match test_support::popover_kind(view.read(app), app) {
            Some(PopoverKind::NavigationMenu {
                forward: listed,
                rows,
            }) if listed == forward => rows.to_vec(),
            other => panic!("expected the navigation menu, got {other:?}"),
        },
    )
}

fn choose_row(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    forward: bool,
    row: NavigationRow,
) {
    cx.update(|window, app| {
        let popover = view.read(app).popover_host.clone();
        popover.update(app, |host, cx| {
            host.context_menu_activate_action(
                ContextMenuAction::NavigateTo { forward, row },
                window,
                cx,
            )
        });
    });
    settle(view, cx);
}

#[gpui::test]
fn a_menu_row_survives_an_index_shift_when_an_earlier_repository_closes(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 3);
    switch_tab(&view, cx, 2);
    select_commit(&view, cx, 2, "survivor");
    let survivor = cursor(&view, cx);
    switch_tab(&view, cx, 3);
    let saved = menu_rows(&view, cx, false).remove(0);
    assert_eq!(saved.entry, survivor);
    dispatch(&view, cx, Msg::CloseRepo { repo_id: RepoId(1) });
    choose_row(&view, cx, false, saved);
    assert_eq!(assert_history(&view, cx, 2, Some("survivor")), survivor);
}

#[gpui::test]
fn a_menu_row_still_opens_the_same_visit_after_its_owner_renames_it(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, REVIEW);
    let review = cursor(&view, cx);
    views.visit(&view, cx, 1, FILE);
    let saved = menu_rows(&view, cx, false).remove(0);
    assert_eq!(saved.entry, review);
    let (host, repository) = host_and_repository(&view, cx, 1);
    let mut renamed = REVIEW.place();
    renamed.label = "Merged review #7".into();
    cx.update(|_, app| {
        host.update_place(&repository, &Views::reviews(), renamed, app)
            .unwrap()
    });
    settle(&view, cx);
    assert_review(&view, cx, 1, FILE, Live);
    assert_eq!(
        rows(&view, cx, false)[0],
        row("Merged review #7", "nav-timeline-1 · Reviews")
    );
    choose_row(&view, cx, false, saved);
    assert_eq!(assert_review(&view, cx, 1, REVIEW, Live), review);
}

#[gpui::test]
fn a_stale_forward_menu_row_cannot_open_an_identically_labelled_replacement(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "base");
    let base = cursor(&view, cx);
    select_commit(&view, cx, 1, "0123456789old");
    step(&view, cx, false);
    let stale = menu_rows(&view, cx, true).remove(0);
    select_commit(&view, cx, 1, "0123456789new");
    let new = cursor(&view, cx);
    step(&view, cx, false);
    let replacement = cx.update(|_, app| view.read(app).navigation_rows(true, app).remove(0));
    assert_eq!(
        (&stale.label, &stale.context),
        (&replacement.label, &replacement.context)
    );
    assert_ne!(stale.entry, replacement.entry);
    choose_row(&view, cx, true, stale);
    assert_eq!(assert_history(&view, cx, 1, Some("base")), base);
    choose_row(&view, cx, true, replacement);
    assert_eq!(assert_history(&view, cx, 1, Some("0123456789new")), new);
}

#[gpui::test]
fn a_listed_place_that_declines_does_not_choose_a_neighbour(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = open_window_with_views(cx, 1);
    views.enter_queue(&view, cx, 1);
    views.visit(&view, cx, 1, DRAFT);
    views.visit(&view, cx, 1, FILE);
    let origin = cursor(&view, cx);
    let saved = menu_rows(&view, cx, false).remove(0);
    assert_eq!(saved.label.as_ref(), "Draft #19");
    views.respond(1, DRAFT, Decline);
    choose_row(&view, cx, false, saved);
    assert_eq!(views.requests(), [(RepoId(1), DRAFT)]);
    assert!(views.displayed().is_empty());
    assert_eq!(cursor(&view, cx), origin);
    assert_review(&view, cx, 1, FILE, Live);
    step(&view, cx, false);
    assert_review(&view, cx, 1, QUEUE, Live);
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
    views.enter_queue(&view, cx, 2);
    views.visit(&view, cx, 2, REVIEW);
    (views, view, cx)
}

/// The list names every place Back leads to, nearest first, with its
/// repository and, outside History, its view; a place that cannot be shown
/// is left out.
#[gpui::test]
fn the_list_names_each_place_with_its_repository_and_view(cx: &mut gpui::TestAppContext) {
    let (views, view, cx) = window_with_places(cx);
    assert_eq!(
        rows(&view, cx, false),
        [
            row("Review queue", "nav-timeline-2 · Reviews"),
            row("Working tree", "nav-timeline-2"),
            row("01234567", "nav-timeline-1"),
            row("Working tree", "nav-timeline-1"),
        ]
    );
    assert_eq!(rows(&view, cx, true), []);

    views.respond(2, QUEUE, Hidden);
    places_changed(&view, cx, 2);
    assert_eq!(rows(&view, cx, false).len(), 3);
    assert_eq!(
        rows(&view, cx, false)[0],
        row("Working tree", "nav-timeline-2")
    );
}

struct NamesHistory;

impl Extension for NamesHistory {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.names-history").unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.name_history_places();
    }
}

/// A product can have History named like every other view.
#[gpui::test]
fn an_extension_can_have_history_places_named(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window_with_extensions(
        cx,
        1,
        vec![Box::new(Views::default()), Box::new(NamesHistory)],
    );
    select_commit(&view, cx, 1, "0123456789abcdef");
    select_view(&view, cx, Some(0));
    assert_eq!(
        rows(&view, cx, false),
        [
            row("01234567", "nav-timeline-1 · History"),
            row("Working tree", "nav-timeline-1 · History"),
        ]
    );
}

#[gpui::test]
fn a_bare_repository_names_its_initial_stop_history(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    let mut state = (*store.snapshot()).clone();
    state.repos[0].repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
    store.replace_snapshot_for_test(Arc::new(state));
    settle(&view, cx);
    select_commit(&view, cx, 1, "tip");
    let back = menu_rows(&view, cx, false);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].label.as_ref(), "History");
}

/// Choosing a far row leaves the intervening visits ahead of it.
#[gpui::test]
fn choosing_a_far_row_goes_to_that_place(cx: &mut gpui::TestAppContext) {
    let (_views, view, cx) = window_with_places(cx);
    let far = menu_rows(&view, cx, false).remove(2);
    assert_eq!(far.label.as_ref(), "01234567");

    choose_row(&view, cx, false, far.clone());
    assert_eq!(
        assert_history(&view, cx, 1, Some("0123456789abcdef")),
        far.entry
    );
    assert_eq!(rows(&view, cx, false).len(), 1);
    assert_eq!(rows(&view, cx, true).len(), 3);

    let visit = far.entry;
    choose_row(&view, cx, false, far);
    assert_eq!(
        assert_history(&view, cx, 1, Some("0123456789abcdef")),
        visit
    );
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

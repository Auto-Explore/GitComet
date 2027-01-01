//! The column of repositories an extension lists on Home.
use super::*;
use gitcomet_extension_api::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const API_HTTPS: &str = "https://example.com/team/api.git";
const API_SSH: &str = "git@example.com:team/api.git";

/// What the fixture extension lists, and what Home asked of it.
struct Forge {
    signal: SlotSignal,
    body: RefCell<RepositoryListingBody>,
    listings: Cell<usize>,
    shown: Cell<usize>,
    connected: Cell<usize>,
    menus: Cell<usize>,
    /// The host of the Settings window the extension last saw open.
    settings: RefCell<Option<WindowHost>>,
}

impl Forge {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            signal: SlotSignal::default(),
            body: RefCell::new(RepositoryListingBody::Loading),
            listings: Cell::new(0),
            shown: Cell::new(0),
            connected: Cell::new(0),
            menus: Cell::new(0),
            settings: RefCell::new(None),
        })
    }

    fn lists(&self, body: RepositoryListingBody) {
        *self.body.borrow_mut() = body;
        self.signal.bump();
    }
}

struct ForgeExtension(Rc<Forge>);

impl Extension for ForgeExtension {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.forge").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let forge = self.0.clone();
        let seen = self.0.clone();
        r.repository_source(
            "repositories",
            RepositorySource::new(self.0.signal.clone(), move |_, _| {
                forge.listings.set(forge.listings.get() + 1);
                RepositoryListing::new("Remote repositories", forge.body.borrow().clone())
                    .with_header_menu("All accounts", |_| {
                        vec![HostedMenuItem::action(HostedAction::new(
                            "Forge connections",
                            |_| {},
                        ))]
                    })
            })
            .on_shown(move |_, _| seen.shown.set(seen.shown.get() + 1)),
        );
    }

    fn window_opened(
        &self,
        host: WindowHost,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Box<dyn WindowExtension>> {
        if host.kind() == gitcomet_core::identity::WindowKind::Settings {
            *self.0.settings.borrow_mut() = Some(host);
        }
        None
    }
}

fn api(forge: &Rc<Forge>) -> ListedRepository {
    let forge = forge.clone();
    ListedRepository::new("1", "team/api", API_HTTPS)
        .with_detail("Private")
        .with_menu(move |_| {
            forge.menus.set(forge.menus.get() + 1);
            vec![HostedMenuItem::action(HostedAction::new(
                "Open on the forge",
                |_| {},
            ))]
        })
}

fn web() -> ListedRepository {
    ListedRepository::new("2", "team/web", "https://example.com/team/web.git")
        .with_detail("Public")
        .with_local("/work/web")
}

fn repositories(rows: Vec<ListedRepository>) -> RepositoryListingBody {
    RepositoryListingBody::Repositories {
        rows: rows.into(),
        caption: None,
    }
}

/// A Home window with one workspace, one recent repository and the fixture
/// extension listing `body`.
fn listed_home(
    cx: &mut gpui::TestAppContext,
    body: impl FnOnce(&Rc<Forge>) -> RepositoryListingBody,
) -> (
    Rc<Forge>,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    listed_home_beside(cx, body, Vec::new())
}

/// As `listed_home`, with `others` installed beside the fixture extension.
fn listed_home_beside(
    cx: &mut gpui::TestAppContext,
    body: impl FnOnce(&Rc<Forge>) -> RepositoryListingBody,
    others: Vec<Box<dyn Extension>>,
) -> (
    Rc<Forge>,
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let forge = Forge::new();
    *forge.body.borrow_mut() = body(&forge);
    let mut extensions: Vec<Box<dyn Extension>> = vec![Box::new(ForgeExtension(forge.clone()))];
    extensions.extend(others);
    cx.update(|cx| super::super::extension_host::install(Registry::build(extensions).unwrap(), cx));
    let (view, cx) = home_view_with(
        cx,
        vec![named_saved_workspace("Alpha", "/work/a")],
        vec![PathBuf::from("/work/c")],
    );
    cx.run_until_parked();
    test_support::redraw(cx);
    (forge, view, cx)
}

fn selected(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> Option<usize> {
    cx.update(|_window, app| view.read(app).home.read(app).selected)
}

fn listed_names(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<String> {
    cx.update(|_window, app| {
        view.read(app)
            .home
            .read(app)
            .rows
            .listed
            .iter()
            .map(|row| match row {
                crate::view::home::ListedRow::Step(step) => step.action.label().to_string(),
                crate::view::home::ListedRow::Repository(repository) => repository.name.to_string(),
            })
            .collect()
    })
}

fn open_menu(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<Vec<String>> {
    cx.run_until_parked();
    test_support::redraw(cx);
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        let open = matches!(
            test_support::popover_kind(view.read(app), app),
            Some(PopoverKind::Hosted { menu: true, .. })
        );
        let labels = host.update(app, |host, cx| host.open_menu_labels_for_test(cx));
        open.then_some(labels)
    })
}

/// The open menu's entries, closing it the way a user does.
fn open_menu_then_close(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<Vec<String>> {
    let labels = open_menu(view, cx);
    if labels.is_some() {
        press(cx, "escape");
    }
    labels
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str, button: gpui::MouseButton) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(at, button, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, button, gpui::Modifiers::default());
}

#[gpui::test]
fn home_without_a_repository_source_has_two_columns(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = home_view_with(cx, Vec::new(), vec![PathBuf::from("/work/c")]);

    assert!(cx.debug_bounds("home_recent_list").is_some());
    assert!(cx.debug_bounds("home_listed_list").is_none());
}

#[gpui::test]
fn home_lists_an_extensions_repositories_in_a_third_column(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));

    let recent = cx.debug_bounds("home_recent_list").unwrap();
    let listed = cx.debug_bounds("home_listed_list").unwrap();
    assert!(listed.left() >= recent.right(), "{listed:?} {recent:?}");
    assert_eq!(listed.top(), recent.top());
    assert_eq!(listed_names(&view, cx), ["team/api", "team/web"]);
    assert!(cx.debug_bounds("home_listed_1").is_some());
    assert!(cx.debug_bounds("home_listed_2").is_some());
}

#[gpui::test]
fn the_listed_column_goes_under_the_others_where_three_do_not_fit(cx: &mut gpui::TestAppContext) {
    let (_forge, _view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    let widths = |cx: &mut gpui::VisualTestContext| {
        [
            "home_workspaces_list",
            "home_recent_list",
            "home_listed_list",
        ]
        .map(|list| cx.debug_bounds(list).unwrap())
    };

    cx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
    test_support::redraw(cx);
    let [workspaces, recent, listed] = widths(cx);
    assert_eq!(listed.top(), recent.top(), "side by side where they fit");
    assert!(listed.left() >= recent.right());
    assert_eq!(listed.size.width, workspaces.size.width);

    cx.simulate_resize(crate::app::main_window_min_size_for_percent(100));
    test_support::redraw(cx);
    let [workspaces, recent, listed] = widths(cx);
    assert_eq!(recent.top(), workspaces.top());
    assert!(
        listed.top() >= recent.bottom().max(workspaces.bottom()),
        "{listed:?} is under {workspaces:?} and {recent:?}"
    );
    assert_eq!(listed.left(), workspaces.left());
    assert_eq!(listed.right(), recent.right(), "and as wide as both");
    assert!(workspaces.size.width >= px(340.0), "{workspaces:?}");
}

fn twelve_listed() -> RepositoryListingBody {
    repositories(
        (0..12)
            .map(|ix| {
                ListedRepository::new(
                    format!("many-{ix}"),
                    format!("team/service-{ix}"),
                    format!("https://example.com/{ix}.git"),
                )
            })
            .collect(),
    )
}

#[gpui::test]
fn the_home_page_scrolls_when_its_columns_do_not_fit(cx: &mut gpui::TestAppContext) {
    let (_forge, _view, cx) = listed_home(cx, |_| twelve_listed());
    cx.simulate_resize(crate::app::main_window_min_size_for_percent(100));
    test_support::redraw(cx);
    let page = cx.debug_bounds("home_scroll").unwrap();
    let before = cx.debug_bounds("home_listed_list").unwrap();
    assert!(before.bottom() > page.bottom(), "{before:?} in {page:?}");

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-60.0))),
        ..Default::default()
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    let after = cx.debug_bounds("home_listed_list").unwrap();
    assert_eq!(after.top(), before.top() - px(60.0));
    let scrollbar = cx.debug_bounds("home_page_scrollbar").unwrap();
    assert_eq!(
        scrollbar.right(),
        page.right(),
        "the page has its own scrollbar"
    );
    assert!(
        scrollbar.left() >= after.right(),
        "beside the columns, not over them: {scrollbar:?} {after:?}"
    );
}

#[gpui::test]
fn the_page_scrolls_to_a_row_the_keyboard_selects_out_of_view(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |_| twelve_listed());
    cx.simulate_resize(crate::app::main_window_min_size_for_percent(100));
    test_support::redraw(cx);
    let page = cx.debug_bounds("home_scroll").unwrap();
    let row = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        test_support::redraw(cx);
        cx.debug_bounds(id).unwrap()
    };
    let fifth = row(cx, "home_listed_many-4");
    assert!(
        fifth.bottom() > page.bottom(),
        "the row starts below the fold: {fifth:?} in {page:?}"
    );

    press(cx, "down down down down down down");
    assert_eq!(selected(&view, cx), Some(6));
    let fifth = row(cx, "home_listed_many-4");
    assert!(
        fifth.top() >= page.top() && fifth.bottom() <= page.bottom(),
        "{fifth:?} is in view of {page:?}"
    );

    press(cx, "up up up up up up");
    assert_eq!(selected(&view, cx), Some(0));
    let workspace = cx.update(|_window, app| {
        let id = crate::workspaces::workspaces(app)[0].id;
        format!("home_workspace_{id}")
    });
    let workspace = row(cx, workspace.leak());
    assert!(
        workspace.top() >= page.top() && workspace.bottom() <= page.bottom(),
        "and back up again: {workspace:?} in {page:?}"
    );
}

#[gpui::test]
fn typing_a_search_brings_the_search_box_back_into_view(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |_| twelve_listed());
    cx.simulate_resize(crate::app::main_window_min_size_for_percent(100));
    test_support::redraw(cx);
    let page = cx.debug_bounds("home_scroll").unwrap();
    let search_box = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        test_support::redraw(cx);
        cx.debug_bounds("home_search").unwrap()
    };

    press(cx, "up");
    assert_eq!(selected(&view, cx), Some(13), "the last listed repository");
    let out_of_view = search_box(cx);
    assert!(
        out_of_view.bottom() <= page.top(),
        "the page scrolled the search box away: {out_of_view:?} above {page:?}"
    );

    cx.update(|_window, app| {
        let input = view.read(app).home.read(app).search_input.clone();
        input.update(app, |input, cx| input.set_text("team", cx));
    });

    let typed_into = search_box(cx);
    assert!(
        typed_into.top() >= page.top() && typed_into.bottom() <= page.bottom(),
        "{typed_into:?} is in view of {page:?}"
    );
}

#[gpui::test]
fn arrows_walk_the_listed_repositories_as_part_of_one_run(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    assert_eq!(selected(&view, cx), Some(0));

    press(cx, "down down");
    assert_eq!(
        selected(&view, cx),
        Some(2),
        "Down continues into the listed repositories"
    );
    press(cx, "down down");
    assert_eq!(selected(&view, cx), Some(0), "and the run wraps around");

    press(cx, "right right");
    assert_eq!(
        selected(&view, cx),
        Some(2),
        "Right reaches the third column"
    );
    press(cx, "down left");
    assert_eq!(
        selected(&view, cx),
        Some(1),
        "Left keeps the place where the column is long enough, else its last row"
    );
}

#[gpui::test]
fn enter_on_a_listed_repository_opens_the_clone_dialog_with_its_address(
    cx: &mut gpui::TestAppContext,
) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    assert!(!clone_dialog(&view, cx).0);

    press(cx, "down down enter");

    assert_eq!(clone_dialog(&view, cx), (true, API_HTTPS.to_owned()));
}

#[gpui::test]
fn clicking_a_listed_repository_that_is_cloned_opens_it_where_it_is(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));

    click(cx, "home_listed_2", gpui::MouseButton::Left);
    test_support::drain_store_worker(&view, cx);

    assert!(!clone_dialog(&view, cx).0);
    let opened = cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .repos
            .iter()
            .any(|repo| repo.spec.workdir == Path::new("/work/web"))
    });
    assert!(opened, "the repository is opened, not cloned again");
}

#[gpui::test]
fn a_listed_repositorys_own_activation_runs_in_place_of_the_hosts(cx: &mut gpui::TestAppContext) {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let acting = |name: &'static str| {
        let activated = activated.clone();
        HostedAction::new(name, move |_| activated.borrow_mut().push(name))
    };
    let (_forge, view, cx) = listed_home(cx, |forge| {
        repositories(vec![
            api(forge).with_activation(acting("api")),
            web().with_activation(acting("web")),
        ])
    });

    click(cx, "home_listed_1", gpui::MouseButton::Left);
    click(cx, "home_listed_2", gpui::MouseButton::Left);
    test_support::drain_store_worker(&view, cx);

    assert_eq!(*activated.borrow(), ["api", "web"]);
    assert!(!clone_dialog(&view, cx).0);
    let opened = cx.update(|_window, app| {
        view.read(app)
            .store
            .snapshot()
            .repos
            .iter()
            .any(|repo| repo.spec.workdir == Path::new("/work/web"))
    });
    assert!(!opened, "the extension's action stands in for opening it");
}

#[test]
fn a_listed_repository_says_what_activating_it_does() {
    let acting = HostedAction::new("Import", |_| {});
    let uncloned = ListedRepository::new("1", "team/api", API_HTTPS);

    assert_eq!(home::listed_verb(&uncloned), "Clone");
    assert_eq!(home::listed_verb(&web()), "Open");
    assert_eq!(
        home::listed_verb(&uncloned.clone().with_activation(acting.clone())),
        "Import"
    );
    assert_eq!(home::listed_verb(&web().with_activation(acting)), "Import");
}

fn menu_entries() -> Option<Vec<String>> {
    Some(vec!["Open on the forge".to_string()])
}

#[gpui::test]
fn shift_f10_opens_the_selected_listed_repositorys_menu(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    assert_eq!(open_menu_then_close(&view, cx), None);

    press(cx, "shift-f10");
    assert_eq!(
        open_menu_then_close(&view, cx),
        None,
        "a workspace has no menu of the extension's"
    );
    assert_eq!(forge.menus.get(), 0);

    press(cx, "down down shift-f10");
    assert_eq!(open_menu_then_close(&view, cx), menu_entries());
    assert_eq!(forge.menus.get(), 1, "the menu is built when it is opened");

    press(cx, "down");
    assert_eq!(
        selected(&view, cx),
        Some(3),
        "the keys are Home's again once the menu has closed"
    );
    press(cx, "shift-f10");
    assert_eq!(
        open_menu_then_close(&view, cx),
        None,
        "a repository without a menu opens none"
    );
}

#[gpui::test]
fn a_right_click_opens_a_listed_repositorys_menu_and_selects_it(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    assert_eq!(selected(&view, cx), Some(0));

    click(cx, "home_listed_1", gpui::MouseButton::Right);

    assert_eq!(open_menu_then_close(&view, cx), menu_entries());
    assert_eq!(selected(&view, cx), Some(2));
    assert!(
        !clone_dialog(&view, cx).0,
        "a right click does not activate the row"
    );
}

#[gpui::test]
fn a_listed_repositorys_button_opens_its_menu_without_activating_the_row(
    cx: &mut gpui::TestAppContext,
) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));

    click(cx, "home_listed_1_menu", gpui::MouseButton::Left);

    assert_eq!(open_menu_then_close(&view, cx), menu_entries());
    assert!(!clone_dialog(&view, cx).0);
}

#[gpui::test]
fn a_listed_repository_with_nothing_in_its_menu_opens_none(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| {
        repositories(vec![api(forge).with_menu(|_| Vec::new()), web()])
    });

    click(cx, "home_listed_1", gpui::MouseButton::Right);
    assert_eq!(open_menu_then_close(&view, cx), None, "an empty menu");

    click(cx, "home_listed_2", gpui::MouseButton::Right);
    assert_eq!(open_menu_then_close(&view, cx), None, "no menu at all");
    assert!(cx.debug_bounds("home_listed_2_menu").is_none());
}

#[gpui::test]
fn the_listings_own_menu_opens_from_its_header(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));

    click(cx, "home_listed_menu", gpui::MouseButton::Left);

    assert_eq!(
        open_menu(&view, cx),
        Some(vec!["Forge connections".to_string()])
    );
}

/// The extension lists `body` now and says so, as it does in each window.
fn relist(
    forge: &Rc<Forge>,
    body: RepositoryListingBody,
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    forge.lists(body);
    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.invalidate_extension_slot(Slot::Home, cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

#[gpui::test]
fn the_listing_is_asked_again_only_after_its_signal_moves(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |_| repositories(vec![web()]));
    press(cx, "down");
    test_support::redraw(cx);
    assert_eq!(forge.listings.get(), 1, "painting again asks nothing");

    relist(&forge, repositories(vec![api(&forge), web()]), &view, cx);

    assert_eq!(forge.listings.get(), 2);
    assert_eq!(listed_names(&view, cx), ["team/api", "team/web"]);
}

#[gpui::test]
fn the_selection_follows_its_repository_to_a_new_place_in_the_listing(
    cx: &mut gpui::TestAppContext,
) {
    let (forge, view, cx) = listed_home(cx, |_| repositories(vec![web()]));
    press(cx, "down down");
    assert_eq!(selected(&view, cx), Some(2));

    relist(&forge, repositories(vec![api(&forge), web()]), &view, cx);

    assert_eq!(selected(&view, cx), Some(3));
}

#[gpui::test]
fn the_selection_stays_on_its_repository_when_a_column_before_it_grows(
    cx: &mut gpui::TestAppContext,
) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    press(cx, "down down");
    assert_eq!(selected(&view, cx), Some(2));

    cx.update(|_window, app| {
        let home = view.read(app).home.clone();
        home.update(app, |home, cx| {
            home.recent_repos.insert(0, PathBuf::from("/work/d"));
            cx.notify();
        });
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    assert_eq!(selected(&view, cx), Some(3));
    press(cx, "enter");
    assert_eq!(clone_dialog(&view, cx), (true, API_HTTPS.to_owned()));
}

#[gpui::test]
fn home_tells_the_source_when_its_list_comes_into_view(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |_| RepositoryListingBody::Loading);
    assert_eq!(forge.shown.get(), 1, "once Home is drawn");
    assert!(listed_names(&view, cx).is_empty());
    assert!(cx.debug_bounds("home_listed_list").is_some());

    cx.update(|_window, app| {
        let home = view.read(app).home.clone();
        home.update(app, |home, cx| home.refresh_repositories(cx));
    });
    cx.run_until_parked();

    assert_eq!(forge.shown.get(), 2, "and when Home's lists are read again");
}

/// Has a window reread Home's lists, as it does when it becomes active.
fn reactivate(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_window, app| {
        let home = view.read(app).home.clone();
        home.update(app, |home, cx| home.refresh_repositories(cx));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_source_is_told_only_while_git_is_there_to_show_its_list(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |_| RepositoryListingBody::Loading);
    assert_eq!(forge.shown.get(), 1);
    let covering_states = [
        (
            gitcomet_core::process::GitExecutableAvailability::Checking,
            "while Git is looked for",
        ),
        (unavailable_git_runtime_state().availability, "without Git"),
    ];
    for (told, (availability, when)) in (1..).zip(covering_states) {
        let mut covered = AppState::test_default();
        covered.git_runtime.availability = availability;
        test_support::publish_state(&view, covered, cx);
        assert!(cx.debug_bounds("home_listed_list").is_none(), "{when}");
        reactivate(&view, cx);
        assert_eq!(forge.shown.get(), told, "nothing is read {when}");

        test_support::publish_state(&view, AppState::test_default(), cx);
        assert!(cx.debug_bounds("home_listed_list").is_some(), "{when}");
        assert_eq!(forge.shown.get(), told + 1, "the list is back: {when}");
    }
}

/// Covers Home's lists in the window of `view`, or uncovers them again.
type Cover = fn(&gpui::Entity<GitCometView>, &mut gpui::VisualTestContext, bool);

fn cover_with_a_document(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    covered: bool,
) {
    cx.update(|_window, app| {
        view.update(app, |root, cx| {
            root.documents_active = covered;
            cx.notify();
        })
    });
}

fn raise_the_gate(
    _view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    gated: bool,
) {
    cx.update(|_window, app| gitcomet_extension_example::review::set_gated(gated, app));
}

#[gpui::test]
fn the_source_is_told_only_while_no_document_or_gate_covers_its_list(
    cx: &mut gpui::TestAppContext,
) {
    let (forge, view, cx) = listed_home_beside(
        cx,
        |_| RepositoryListingBody::Loading,
        vec![Box::new(
            gitcomet_extension_example::review::ReviewExtension,
        )],
    );
    assert_eq!(forge.shown.get(), 1);
    let covers: [(Cover, &str); 2] = [
        (cover_with_a_document, "behind a document"),
        (raise_the_gate, "behind a window gate"),
    ];
    for (told, (cover, whereabouts)) in (1..).zip(covers) {
        cover(&view, cx, true);
        cx.run_until_parked();
        test_support::redraw(cx);
        assert!(
            cx.debug_bounds("home_listed_list").is_none(),
            "{whereabouts}"
        );
        reactivate(&view, cx);
        assert_eq!(forge.shown.get(), told, "nothing is read {whereabouts}");

        cover(&view, cx, false);
        cx.run_until_parked();
        test_support::redraw(cx);
        assert!(
            cx.debug_bounds("home_listed_list").is_some(),
            "{whereabouts}"
        );
        assert_eq!(
            forge.shown.get(),
            told + 1,
            "the list is back: {whereabouts}"
        );
    }
}

#[gpui::test]
fn returning_to_home_tells_the_source_once(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |_| RepositoryListingBody::Loading);
    let shows = |cx: &mut gpui::VisualTestContext, state: AppState| {
        test_support::publish_state(&view, state, cx);
        cx.run_until_parked();
    };
    assert_eq!(forge.shown.get(), 1);

    shows(cx, view_state_with_active_ready_repo(RepoId(1)));
    assert!(cx.debug_bounds("home_listed_list").is_none());
    assert_eq!(forge.shown.get(), 1, "leaving Home tells it nothing");

    shows(cx, AppState::test_default());
    assert!(cx.debug_bounds("home_listed_list").is_some());
    assert_eq!(
        forge.shown.get(),
        2,
        "closing the last repository shows Home once"
    );
}

#[gpui::test]
fn the_search_filters_setup_steps_so_enter_runs_none_it_hid(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| {
        let forge = forge.clone();
        RepositoryListingBody::Setup {
            message: "Connect an account to list its repositories.".into(),
            steps: vec![
                SetupStep::new(HostedAction::new("Connect GitHub", move |_| {
                    forge.connected.set(forge.connected.get() + 1)
                }))
                .with_detail("github.com"),
            ],
        }
    });
    let search = |cx: &mut gpui::VisualTestContext, text: &'static str| {
        cx.update(|_window, app| {
            let input = view.read(app).home.read(app).search_input.clone();
            input.update(app, |input, cx| input.set_text(text, cx));
        });
        cx.run_until_parked();
        test_support::redraw(cx);
    };

    search(cx, "nothing-like-it");
    assert!(listed_names(&view, cx).is_empty());
    assert!(cx.debug_bounds("home_column_note").is_none());
    press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(forge.connected.get(), 0);

    search(cx, "github.com");
    assert_eq!(listed_names(&view, cx), ["Connect GitHub"]);
    assert_eq!(selected(&view, cx), Some(0));
    press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(forge.connected.get(), 1, "a step found by its note runs");
}

#[gpui::test]
fn a_listed_repositorys_name_has_its_whole_text_as_a_tooltip(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let name = cx.debug_bounds("home_listed_1").unwrap();

    cx.simulate_mouse_move(
        name.origin + gpui::point(px(60.0), px(12.0)),
        None,
        gpui::Modifiers::default(),
    );
    test_support::wait_for_native_tooltip(cx);

    let tooltip = test_support::tooltip_text(cx, &view).map(|text| text.to_string());
    assert_eq!(tooltip.as_deref(), Some("team/api"));
}

#[gpui::test]
fn setup_steps_are_rows_that_run_when_activated(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| {
        let forge = forge.clone();
        RepositoryListingBody::Setup {
            message: "Connect an account to list its repositories.".into(),
            steps: vec![SetupStep::new(HostedAction::new(
                "Connect GitHub",
                move |_| forge.connected.set(forge.connected.get() + 1),
            ))],
        }
    });
    assert_eq!(listed_names(&view, cx), ["Connect GitHub"]);
    let frame = cx.debug_bounds("home_listed_list").unwrap();
    let note = cx.debug_bounds("home_column_note").unwrap();
    let step = cx.debug_bounds("home_listed_step_0").unwrap();
    assert!(frame.contains(&note.center()) && note.bottom() <= step.top());

    press(cx, "down down enter");
    cx.run_until_parked();
    assert_eq!(forge.connected.get(), 1, "Enter runs the selected step");

    click(cx, "home_listed_step_0", gpui::MouseButton::Left);
    cx.run_until_parked();
    assert_eq!(forge.connected.get(), 2, "and so does a click");
    assert!(!clone_dialog(&view, cx).0);
}

#[gpui::test]
fn the_search_filters_listed_repositories_by_name_and_note(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge), web()]));
    let search = |cx: &mut gpui::VisualTestContext, text: &'static str| {
        cx.update(|_window, app| {
            let input = view.read(app).home.read(app).search_input.clone();
            input.update(app, |input, cx| input.set_text(text, cx));
        });
        cx.run_until_parked();
        test_support::redraw(cx);
    };

    search(cx, "WEB");
    assert_eq!(listed_names(&view, cx), ["team/web"]);
    search(cx, "private");
    assert_eq!(listed_names(&view, cx), ["team/api"]);
    search(cx, "nothing-like-it");
    assert!(listed_names(&view, cx).is_empty());
}

#[gpui::test]
fn an_extension_opens_the_clone_dialog_with_an_address_of_its_choice(
    cx: &mut gpui::TestAppContext,
) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());

    cx.update(|_window, app| host.open_clone_dialog(API_SSH, app))
        .unwrap();

    assert_eq!(clone_dialog(&view, cx), (true, API_SSH.to_owned()));
}

/// A Settings window beside what is already open, with the host the fixture
/// extension was handed for it.
fn settings_window(
    forge: &Rc<Forge>,
    cx: &mut gpui::TestAppContext,
) -> (gpui::WindowId, WindowHost) {
    let window = cx.update(|app| {
        app.open_window(Default::default(), |window, cx| {
            cx.new(|cx| SettingsWindowView::new(window, cx))
        })
        .expect("the Settings window opens")
    });
    cx.run_until_parked();
    let host = forge.settings.borrow_mut().take();
    (
        window.window_id(),
        host.expect("the extension saw Settings open"),
    )
}

#[gpui::test]
fn a_settings_window_opens_the_clone_dialog_in_the_main_window(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let (_, settings) = settings_window(&forge, cx);

    let opened_in = cx.update(|_window, app| {
        assert_eq!(
            settings.open_clone_dialog(API_SSH, app),
            Err(HostError::Unsupported)
        );
        let main = settings.main_window(app)?;
        main.open_clone_dialog(API_SSH, app)?;
        Ok::<_, HostError>(main.id())
    });

    let main = cx.update(|_window, app| {
        view.read(app)
            .extension_window
            .as_ref()
            .unwrap()
            .host()
            .id()
    });
    assert_eq!(opened_in, Ok(main));
    assert_eq!(clone_dialog(&view, cx), (true, API_SSH.to_owned()));
}

#[gpui::test]
fn the_main_window_of_a_main_window_is_itself_with_another_in_front(cx: &mut gpui::TestAppContext) {
    let (_forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let host = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (_other, in_front) = GitCometView::open_test_window(cx, store, events);
    in_front.update(|window, _app| window.activate());
    in_front.run_until_parked();

    let main = in_front.update(|_window, app| host.main_window(app));

    assert_eq!(main.map(|main| main.id()), Ok(host.id()));
}

#[gpui::test]
fn a_settings_window_whose_main_window_closed_is_told_so(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let (_, settings) = settings_window(&forge, cx);
    assert!(cx.update(|_window, app| settings.main_window(app)).is_ok());

    cx.update(|window, _app| window.remove_window());
    cx.run_until_parked();
    drop(view);

    let (main, hosts_kept) = cx.cx.update(|app| {
        (
            settings.main_window(app),
            super::super::extension_host::open_host_count(app),
        )
    });
    assert_eq!(main.map(|main| main.id()), Err(HostError::WindowClosed));
    assert_eq!(hosts_kept, 0, "a closed window's host is forgotten");
}

#[gpui::test]
fn a_settings_window_with_no_main_window_open_is_told_so(cx: &mut gpui::TestAppContext) {
    let forge = Forge::new();
    cx.update(|app| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(ForgeExtension(forge.clone()))]).unwrap(),
            app,
        )
    });
    let (_, settings) = settings_window(&forge, cx);

    let main = cx.update(|app| settings.main_window(app));

    assert_eq!(main.map(|main| main.id()), Err(HostError::WindowClosed));
}

#[gpui::test]
fn a_window_asked_forward_becomes_the_active_one(cx: &mut gpui::TestAppContext) {
    let (forge, view, cx) = listed_home(cx, |forge| repositories(vec![api(forge)]));
    let main = cx.update(|_window, app| view.read(app).extension_window.as_ref().unwrap().host());
    let main_window = cx.window_handle().window_id();
    let (settings_window, settings) = settings_window(&forge, cx);
    let active = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_window, app| app.active_window().map(|window| window.window_id()))
    };

    cx.update(|_window, app| settings.activate(app)).unwrap();
    assert_eq!(active(cx), Some(settings_window));

    cx.update(|_window, app| main.activate(app)).unwrap();
    assert_eq!(active(cx), Some(main_window));
}

/// A square picture of one colour, as a forge serves an owner's avatar.
#[cfg(target_os = "linux")]
fn picture(rgb: [u8; 3]) -> gpui::ImageSource {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(36, 36, image::Rgb(rgb))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        png.into_inner(),
    ))
    .into()
}

#[cfg(target_os = "linux")]
fn preview_states(forge: &Rc<Forge>) -> Vec<(&'static str, RepositoryListingBody, &'static str)> {
    let several = || {
        vec![
            api(forge).with_image(picture([36, 122, 204])),
            web().with_image(picture([204, 122, 36])),
            ListedRepository::new(
                "3",
                "a-rather-long-organisation-name/a-repository-with-a-long-name-of-its-own",
                "https://example.com/long/name.git",
            )
            .with_detail("Internal · updated 3 days ago")
            .with_icon("icons/cloud.svg")
            .with_menu(|_| Vec::new()),
            ListedRepository::new(
                "4",
                "someone/notes",
                "https://example.com/someone/notes.git",
            ),
        ]
    };
    let many = (0..20)
        .map(|ix| {
            ListedRepository::new(
                format!("many-{ix}"),
                format!("team/service-{ix:02}"),
                format!("https://example.com/team/service-{ix}.git"),
            )
            .with_detail("Private · updated yesterday")
            .with_image(picture([90, 160, 90]))
        })
        .collect::<Vec<_>>();
    let step = |label: &'static str, detail: &'static str| {
        SetupStep::new(HostedAction::new(label, |_| {}))
            .with_icon("icons/cloud.svg")
            .with_detail(detail)
    };
    vec![
        ("repositories", repositories(several()), ""),
        (
            "caption",
            RepositoryListingBody::Repositories {
                rows: several().into(),
                caption: Some(
                    "GitHub shares 4 repositories. Choose more on GitHub to list them here.".into(),
                ),
            },
            "",
        ),
        ("many", repositories(many), ""),
        ("filtered", repositories(several()), "notes"),
        ("filtered-none", repositories(several()), "nothing-like-it"),
        ("none", repositories(Vec::new()), ""),
        ("loading", RepositoryListingBody::Loading, ""),
        (
            "setup",
            RepositoryListingBody::Setup {
                message: "Connect an account to list its repositories here.".into(),
                steps: vec![
                    step("Connect GitHub", "github.com"),
                    step("Connect GitLab", "gitlab.com or your own instance"),
                    step(
                        "Connect another forge",
                        "Gitea, Forgejo, Bitbucket, Azure DevOps",
                    ),
                ],
            },
            "",
        ),
    ]
}

/// Puts the window in `theme` at `percent`, and gives Home these recent
/// repositories, no pinned ones and this search.
#[cfg(target_os = "linux")]
fn stage_home(
    cx: &mut gpui::HeadlessAppContext,
    handle: gpui::WindowHandle<GitCometView>,
    theme: AppTheme,
    percent: u32,
    recent: &[&str],
    query: &str,
) {
    handle
        .update(cx, |view, window, cx| {
            view.set_theme(theme, cx);
            crate::ui_scale::set_default(cx, percent);
            view.apply_ui_scale_percent(percent, window, cx);
            crate::ui_scale::apply_to_window(window, percent);
            view.home.update(cx, |home, cx| {
                home.recent_repos = recent
                    .iter()
                    .map(|name| PathBuf::from("/home/someone/src").join(name))
                    .collect();
                home.pinned_repos.clear();
                home.search_input
                    .update(cx, |input, cx| input.set_text(query, cx));
                cx.notify();
            });
        })
        .unwrap();
}

/// Draws Home in each state of the listed column, in both themes, and saves
/// one picture per state under `directory`.
#[cfg(target_os = "linux")]
fn capture_home(
    cx: &mut gpui::HeadlessAppContext,
    forge: Option<&Rc<Forge>>,
    size: gpui::Size<gpui::Pixels>,
    percent: u32,
    name: &str,
    directory: &std::path::Path,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    cx.update(|app| crate::ui_scale::set_default(app, percent));
    let handle = cx
        .open_window(size, |window, app| {
            app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
        })
        .unwrap();
    let states = match forge {
        Some(forge) => preview_states(forge),
        None => vec![("two-columns", RepositoryListingBody::Loading, "")],
    };
    for (theme_name, theme) in [
        ("dark", AppTheme::gitcomet_dark()),
        ("light", AppTheme::gitcomet_light()),
    ] {
        for (state, body, query) in &states {
            for selected in [None, Some(5)] {
                if let Some(forge) = forge {
                    forge.lists(body.clone());
                }
                let recent = ["gitcomet", "website", "notes"];
                stage_home(cx, handle, theme, percent, &recent, query);
                cx.run_until_parked();
                cx.update_window(handle.into(), |_, window, app| {
                    let _ = window.draw(app);
                })
                .unwrap();
                handle
                    .update(cx, |view, _window, cx| {
                        view.home.update(cx, |home, cx| {
                            home.selected =
                                Some(selected.map_or(0, |ix| ix.min(home.rows.listed.len() + 4)));
                            cx.notify();
                        });
                    })
                    .unwrap();
                cx.update_window(handle.into(), |_, window, app| {
                    window.refresh();
                    let _ = window.draw(app);
                })
                .unwrap();
                let pick = if selected.is_some() { "-selected" } else { "" };
                cx.capture_screenshot(handle.into())
                    .unwrap()
                    .save(
                        directory.join(format!("{name}-{theme_name}-{percent}-{state}{pick}.png")),
                    )
                    .unwrap();
            }
        }
    }
}

/// Draws Home at its smallest size with the page scrolled down to its last
/// listed row, and again once a search is typed there, in both themes.
#[cfg(target_os = "linux")]
fn capture_search_after_scroll(
    cx: &mut gpui::HeadlessAppContext,
    forge: &Rc<Forge>,
    percent: u32,
    directory: &std::path::Path,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    cx.update(|app| crate::ui_scale::set_default(app, percent));
    let size = crate::app::main_window_min_size_for_percent(percent);
    let handle = cx
        .open_window(size, |window, app| {
            app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
        })
        .unwrap();
    forge.lists(twelve_listed());
    let draw = |cx: &mut gpui::HeadlessAppContext| {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, app| {
            window.refresh();
            let _ = window.draw(app);
        })
        .unwrap();
    };
    let search_box_in_view = |cx: &mut gpui::HeadlessAppContext| {
        let bounds = |cx: &mut gpui::HeadlessAppContext, selector| {
            cx.debug_bounds(handle.into(), selector).unwrap().unwrap()
        };
        let (page, search_box) = (bounds(cx, "home_scroll"), bounds(cx, "home_search"));
        search_box.top() >= page.top() && search_box.bottom() <= page.bottom()
    };
    for (theme_name, theme) in [
        ("dark", AppTheme::gitcomet_dark()),
        ("light", AppTheme::gitcomet_light()),
    ] {
        stage_home(cx, handle, theme, percent, &["gitcomet"], "");
        draw(cx);
        handle
            .update(cx, |view, _window, cx| {
                view.home.update(cx, |home, cx| {
                    let rows = &home.rows;
                    let last =
                        rows.workspaces.len() + rows.repositories.len() + rows.listed.len() - 1;
                    home.selected = Some(last);
                    let page = home.page_scroll();
                    page.set_offset(gpui::point(px(0.0), -page.max_offset().y));
                    cx.notify();
                });
            })
            .unwrap();
        draw(cx);
        assert!(!search_box_in_view(cx), "the page scrolled the search away");
        let save = |cx: &mut gpui::HeadlessAppContext, state: &str| {
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(directory.join(format!("smallest-{theme_name}-{percent}-{state}.png")))
                .unwrap();
        };
        save(cx, "scrolled-to-last-row");

        handle
            .update(cx, |view, _window, cx| {
                let input = view.home.read(cx).search_input.clone();
                input.update(cx, |input, cx| input.set_text("team", cx));
            })
            .unwrap();
        draw(cx);
        assert!(search_box_in_view(cx), "the search typed into is in view");
        save(cx, "search-typed-after-scroll");
    }
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders Home previews using the native text backend and a GPU"]
fn home_listed_repositories_visual_capture() {
    let directory = std::env::var_os("GITCOMET_HOME_PREVIEWS").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/home-preview"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&directory).unwrap();
    let workspaces = || {
        vec![
            named_saved_workspace("Website", "/home/someone/src/website"),
            named_saved_workspace("Release work", "/home/someone/src/gitcomet"),
        ]
    };
    let context = || {
        gpui::HeadlessAppContext::with_platform(
            gpui_platform::current_platform(true).text_system(),
            Arc::new(crate::assets::GitCometAssets::default()),
            || {
                Some(Box::new(
                    gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
                ))
            },
        )
    };
    let sizes = |percent: u32| {
        [
            ("roomy", gpui::size(px(1700.0), px(1100.0))),
            ("laptop", gpui::size(px(1280.0), px(800.0))),
            (
                "smallest",
                crate::app::main_window_min_size_for_percent(percent),
            ),
        ]
    };

    let mut plain = context();
    plain.update(|app| crate::workspaces::initialize_for_test(app, workspaces()));
    for percent in [100, 200] {
        for (name, size) in sizes(percent) {
            if percent == 200 && name != "smallest" {
                continue;
            }
            capture_home(&mut plain, None, size, percent, name, &directory);
        }
    }
    drop(plain);

    let mut cx = context();
    let forge = Forge::new();
    cx.update(|app| {
        crate::workspaces::initialize_for_test(app, workspaces());
        super::super::extension_host::install(
            Registry::build(vec![Box::new(ForgeExtension(forge.clone()))]).unwrap(),
            app,
        );
    });
    for percent in [100, 200] {
        for (name, size) in sizes(percent) {
            if percent == 200 && name != "smallest" {
                continue;
            }
            capture_home(&mut cx, Some(&forge), size, percent, name, &directory);
        }
        capture_search_after_scroll(&mut cx, &forge, percent, &directory);
    }
}

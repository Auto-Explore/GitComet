//! Data extensions keep with History visits comes back when Back, Forward or
//! the history menu returns to the visit.

use super::*;
use crate::view::extension_panels::RepoKey;
use gitcomet_state::model::NavEntryId;
use gitcomet_ui_kit::test_support::VisualTestContext;

#[derive(Default)]
struct VisitsFixture {
    /// What the extension shows now; a restore of "lens" puts its data here.
    shown: String,
    restored: Vec<(u64, &'static str, String)>,
    /// State observations and restores, in the order they ran.
    order: Vec<&'static str>,
}

/// Keeps text with History visits under two contributions, "lens" and
/// "notes", and records what each restore hands back.
#[derive(Clone, Default)]
struct Visits(Rc<RefCell<VisitsFixture>>);

impl Visits {
    fn show(&self, shown: &str) {
        self.0.borrow_mut().shown = shown.to_owned();
    }

    fn restored(&self) -> Vec<(u64, &'static str, String)> {
        std::mem::take(&mut self.0.borrow_mut().restored)
    }
}

impl Extension for Visits {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.visits").unwrap()
    }

    fn register(&self, registrar: &mut Registrar) {
        for local in ["lens", "notes"] {
            let visits = self.clone();
            registrar.history_visit_handler(
                local,
                HistoryVisitHandler::new(move |context, data, _, _| {
                    let data = data.downcast_ref::<String>().expect("text").clone();
                    let mut fixture = visits.0.borrow_mut();
                    fixture.order.push("restored");
                    fixture
                        .restored
                        .push((context.repository.repo_id().0, local, data.clone()));
                    if local == "lens" {
                        fixture.shown = data;
                    }
                }),
            );
        }
    }
}

fn contribution(local: &str) -> ContributionId {
    ExtensionId::new("com.example.visits")
        .unwrap()
        .contribution(local.to_owned())
        .unwrap()
}

fn open_window_with_visits(
    cx: &mut gpui::TestAppContext,
    repo_count: u64,
) -> (Visits, gpui::Entity<GitCometView>, &mut VisualTestContext) {
    let visits = Visits::default();
    let (view, cx) = open_window_with_extensions(
        cx,
        repo_count,
        vec![Box::new(Views::default()), Box::new(visits.clone())],
    );
    (visits, view, cx)
}

fn keep(
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
    repo: u64,
    local: &str,
    data: &str,
) {
    let (host, repository) = host_and_repository(view, cx, repo);
    cx.update(|_, app| {
        host.update_history_visit(&repository, &contribution(local), data.to_owned(), app)
            .unwrap()
    });
}

fn restoring(repo: u64, local: &'static str, data: &str) -> (u64, &'static str, String) {
    (repo, local, data.to_owned())
}

#[gpui::test]
fn back_and_forward_hand_each_history_visit_what_was_kept_there_last(
    cx: &mut gpui::TestAppContext,
) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    select_commit(&view, cx, 1, "second");
    keep(&view, cx, 1, "lens", "replaced");
    keep(&view, cx, 1, "lens", "second");
    keep(&view, cx, 1, "notes", "second");
    select_commit(&view, cx, 1, "third");

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
    assert_eq!(
        visits.restored(),
        [
            restoring(1, "lens", "second"),
            restoring(1, "notes", "second")
        ]
    );
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("first"));
    assert_eq!(visits.restored(), [restoring(1, "lens", "first")]);
    step(&view, cx, true);
    step(&view, cx, true);
    assert_history(&view, cx, 1, Some("third"));
    assert_eq!(
        visits.restored(),
        [
            restoring(1, "lens", "second"),
            restoring(1, "notes", "second")
        ],
        "a visit with nothing kept restores nothing"
    );
}

#[gpui::test]
fn choosing_a_history_visit_from_the_back_menu_hands_back_its_data(cx: &mut gpui::TestAppContext) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    let first = cursor(&view, cx);
    select_commit(&view, cx, 1, "second");
    select_commit(&view, cx, 1, "third");

    let row = menu_rows(&view, cx, false)
        .into_iter()
        .find(|row| row.entry == first)
        .expect("Back lists the first step");
    choose_row(&view, cx, false, row);
    assert_eq!(assert_history(&view, cx, 1, Some("first")), first);
    assert_eq!(visits.restored(), [restoring(1, "lens", "first")]);
}

#[gpui::test]
fn data_kept_while_a_view_is_in_front_comes_back_when_back_leaves_the_view(
    cx: &mut gpui::TestAppContext,
) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    select_view(&view, cx, Some(REVIEWS));
    keep(&view, cx, 1, "lens", "kept behind the view");

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("first"));
    assert_eq!(
        visits.restored(),
        [restoring(1, "lens", "kept behind the view")]
    );
}

#[gpui::test]
fn going_to_history_again_is_a_new_visit_that_restores_nothing(cx: &mut gpui::TestAppContext) {
    let (visits, view, cx) = open_window_with_visits(cx, 2);
    switch_tab(&view, cx, 2);
    select_commit(&view, cx, 2, "first");
    keep(&view, cx, 2, "lens", "first");
    select_view(&view, cx, Some(REVIEWS));
    select_view(&view, cx, None);
    assert_history(&view, cx, 2, Some("first"));

    // From another tab, a plain jump to History is a new visit too.
    switch_tab(&view, cx, 1);
    let (host, repository) = host_and_repository(&view, cx, 2);
    cx.update(|_, app| {
        host.navigate(&repository, ViewTarget::History, None, app)
            .unwrap()
    });
    settle(&view, cx);
    assert_history(&view, cx, 2, Some("first"));
    assert_eq!(visits.restored(), []);
}

#[gpui::test]
fn a_contribution_without_a_handler_cannot_keep_data(cx: &mut gpui::TestAppContext) {
    let (_, view, cx) = open_window_with_visits(cx, 1);
    let (host, repository) = host_and_repository(&view, cx, 1);
    let kept = cx.update(|_, app| {
        host.update_history_visit(&repository, &contribution("unregistered"), (), app)
    });
    assert_eq!(kept, Err(HostError::Unsupported));
}

#[gpui::test]
fn each_return_hands_back_the_visits_own_data_after_state_observers_ran(
    cx: &mut gpui::TestAppContext,
) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    let (host, repository) = host_and_repository(&view, cx, 1);
    let tagger = visits.clone();
    // Tags every History visit with what the extension shows, so arriving by
    // Back stores the state being left until the restore puts the visit's own back.
    let _tagging = cx.update(|_, app| {
        host.observe_selected(
            |state| state.repos[0].navigation.history_entry(),
            move |host, _, cx| {
                let shown = {
                    let mut fixture = tagger.0.borrow_mut();
                    fixture.order.push("observed");
                    fixture.shown.clone()
                };
                host.update_history_visit(&repository, &contribution("lens"), shown, cx)
                    .unwrap();
            },
            app,
        )
        .unwrap()
    });
    visits.show("first state");
    select_commit(&view, cx, 1, "first");
    visits.show("second state");
    select_commit(&view, cx, 1, "second");

    for (forward, data) in [
        (false, "first state"),
        (true, "second state"),
        (false, "first state"),
    ] {
        visits.0.borrow_mut().order.clear();
        step(&view, cx, forward);
        assert_eq!(visits.restored(), [restoring(1, "lens", data)]);
        assert_eq!(
            visits.0.borrow().order,
            ["observed", "restored"],
            "the restore runs after state observers saw the arrival"
        );
    }
}

#[gpui::test]
fn data_follows_its_step_when_a_ctrl_click_rewrites_it_in_place(cx: &mut gpui::TestAppContext) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    dispatch(&view, cx, toggle(1, "second"));
    select_commit(&view, cx, 1, "third");

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
    assert_eq!(visits.restored(), [restoring(1, "lens", "first")]);
}

#[gpui::test]
fn a_rewrite_and_a_new_step_in_one_publication_leave_the_data_on_the_rewritten_step(
    cx: &mut gpui::TestAppContext,
) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    let store = ready_store(&view, cx, 1);
    cx.update(|_, _| {
        for msg in [toggle(1, "second"), select(1, "third")] {
            store.dispatch(msg);
        }
        reduced(&store);
    });
    settle(&view, cx);
    assert_history(&view, cx, 1, Some("third"));

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
    assert_eq!(visits.restored(), [restoring(1, "lens", "first")]);
    step(&view, cx, true);
    assert_history(&view, cx, 1, Some("third"));
    assert_eq!(
        visits.restored(),
        [],
        "the new step starts with nothing kept"
    );
}

#[gpui::test]
fn data_kept_with_a_step_survives_another_contribution_keeping_data_with_its_rewrite(
    cx: &mut gpui::TestAppContext,
) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    let store = ready_store(&view, cx, 1);
    cx.update(|_, _| {
        store.dispatch(toggle(1, "second"));
        reduced(&store);
    });
    // The window has not shown the rewrite yet; the update names it anyway.
    keep(&view, cx, 1, "notes", "rewrite");
    settle(&view, cx);
    select_commit(&view, cx, 1, "third");

    step(&view, cx, false);
    assert_eq!(
        visits.restored(),
        [
            restoring(1, "lens", "first"),
            restoring(1, "notes", "rewrite")
        ]
    );
}

/// The active repository and the History entry it is on.
fn current_history(
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
) -> (RepoKey, Option<NavEntryId>) {
    cx.update(|_, app| {
        let repo = view
            .read(app)
            .active_repo()
            .expect("a repository is active");
        (repo_key(repo), repo.navigation.history_entry())
    })
}

/// How many contributions kept data with that entry of that repository.
fn kept_with(
    view: &gpui::Entity<GitCometView>,
    cx: &mut VisualTestContext,
    (repo, entry): (RepoKey, Option<NavEntryId>),
) -> usize {
    cx.update(|_, app| {
        let navigation = &view.read(app).repositories.navigation;
        navigation.visit_data.borrow().kept(repo, entry).len()
    })
}

#[gpui::test]
fn an_update_names_the_step_the_store_is_on_even_mid_reduce(cx: &mut gpui::TestAppContext) {
    let (visits, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    let store = ready_store(&view, cx, 1);
    cx.update(|_, _| {
        store.dispatch(select(1, "second"));
        reduced(&store);
    });
    let (host, repository) = host_and_repository(&view, cx, 1);
    cx.update(|_, app| {
        let _reducing = store.hold_state_for_test();
        host.update_history_visit(&repository, &contribution("lens"), "second".to_owned(), app)
            .unwrap();
    });
    settle(&view, cx);
    select_commit(&view, cx, 1, "third");

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
    assert_eq!(visits.restored(), [restoring(1, "lens", "second")]);
    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("first"));
    assert_eq!(visits.restored(), []);
}

#[gpui::test]
fn a_reload_drops_what_was_kept_with_history(cx: &mut gpui::TestAppContext) {
    let (_, view, cx) = open_window_with_visits(cx, 1);
    select_commit(&view, cx, 1, "first");
    keep(&view, cx, 1, "lens", "first");
    let kept = current_history(&view, cx);
    assert_eq!(kept_with(&view, cx, kept), 1);

    dispatch(&view, cx, Msg::ReloadRepo { repo_id: RepoId(1) });
    assert_eq!(kept_with(&view, cx, kept), 0);
}

#[gpui::test]
fn closing_a_repository_drops_what_was_kept_with_its_history(cx: &mut gpui::TestAppContext) {
    let (_, view, cx) = open_window_with_visits(cx, 2);
    switch_tab(&view, cx, 2);
    select_commit(&view, cx, 2, "first");
    keep(&view, cx, 2, "lens", "first");
    let kept = current_history(&view, cx);
    assert_eq!(kept_with(&view, cx, kept), 1);

    dispatch(&view, cx, Msg::CloseRepo { repo_id: RepoId(2) });
    assert_eq!(kept_with(&view, cx, kept), 0);
}

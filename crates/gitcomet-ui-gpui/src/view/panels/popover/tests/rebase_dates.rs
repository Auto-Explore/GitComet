use super::branch::{TrackingRepo, click_debug_selector as click, create_tracking_store, wait_until};
use super::*;
use crate::view::author_dates;
use crate::view::test_support::{redraw, sync_store_snapshot};
use gitcomet_state::store::AppStore;

struct Fixture {
    view: gpui::Entity<GitCometView>,
    store: AppStore,
    repo: Arc<TrackingRepo>,
    repo_id: RepoId,
}

impl Fixture {
    fn open<'a>(
        cx: &'a mut gpui::TestAppContext,
        label: &str,
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let (store, events, repo, _workdir) = create_tracking_store(label);
        let repo_id = store.snapshot().active_repo.unwrap();
        let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
        cx.update(|window, _| window.activate());
        let fixture = Self {
            view,
            store,
            repo,
            repo_id,
        };
        fixture.sync(cx);
        (fixture, cx)
    }

    fn sync(&self, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, app| self.view.update(app, sync_store_snapshot));
        cx.run_until_parked();
        redraw(cx);
    }

    fn ask_to_rebase(&self, cx: &mut gpui::VisualTestContext) {
        let kind = PopoverKind::RebaseOntoConfirm {
            repo_id: self.repo_id,
            onto: "main".into(),
        };
        cx.update(|window, app| {
            self.view.update(app, |view, cx| {
                view.open_popover_centered(kind, window, cx);
            });
        });
        cx.run_until_parked();
        redraw(cx);
    }

    fn plan_interactive_rebase(&self, cx: &mut gpui::VisualTestContext) {
        let repo_id = self.repo_id;
        self.store.dispatch(Msg::LoadInteractiveRebaseSetup {
            repo_id,
            base: "HEAD~1".into(),
        });
        wait_until("the plan", || {
            let state = self.store.snapshot();
            let setup = state.repos[0].interactive_rebase_setup.as_ref();
            setup.is_some_and(|setup| matches!(setup.entries, Loadable::Ready(_)))
        });
        self.sync(cx);
    }

    #[track_caller]
    fn assert_ran(&self, expected: &str) {
        wait_until(expected, || {
            self.repo.actions().iter().any(|done| done == expected)
        });
    }
}

fn press(cx: &mut gpui::VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    redraw(cx);
}

fn is_ticked(cx: &mut gpui::VisualTestContext) -> bool {
    cx.debug_bounds("irebase_author_dates_check").is_some()
}

#[gpui::test]
fn the_rebase_dialog_dates_commits_as_chosen_each_time(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, "rebase-dates-dialog");
    fixture.ask_to_rebase(cx);
    click(cx, "rebase_onto_author_dates");
    press(cx, "space");
    press(cx, "space");
    click(cx, "rebase_onto_go");
    fixture.assert_ran("rebase:main:FromAuthor");
    fixture.sync(cx);

    // Enter starts it at once, and the last choice is not remembered.
    fixture.ask_to_rebase(cx);
    press(cx, "enter");
    fixture.assert_ran("rebase:main:Now");
}

#[gpui::test]
fn the_interactive_view_dates_commits_as_chosen(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, "rebase-dates-interactive");
    fixture.plan_interactive_rebase(cx);
    assert_eq!(
        crate::kit::test_support::hover_tooltip(cx, "irebase_author_dates").as_deref(),
        Some(author_dates::EFFECTS)
    );
    assert!(!is_ticked(cx));
    click(cx, "irebase_author_dates");
    redraw(cx);
    assert!(is_ticked(cx));
    // It is a change of the plan like any other.
    click(cx, "irebase_reset");
    redraw(cx);
    assert!(!is_ticked(cx));

    click(cx, "irebase_author_dates");
    click(cx, "irebase_start");
    fixture.assert_ran("interactive-rebase:HEAD~1:FromAuthor");
    fixture.sync(cx);

    fixture.plan_interactive_rebase(cx);
    assert!(!is_ticked(cx), "leaving the view forgets it");
    click(cx, "irebase_start");
    fixture.assert_ran("interactive-rebase:HEAD~1:Now");
}

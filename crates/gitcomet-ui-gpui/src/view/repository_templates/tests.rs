use super::TemplatesFolder;
use crate::view::test_support::{
    TestBackend, app_state_with_repo, opening_repo_state, push_test_state,
};
use crate::view::{GitCometView, PopoverKind, RepoId, mod_helpers::ToastAction};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_state::model::{AppState, Loadable, RepoState};
use gitcomet_state::store::AppStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NEW: RepoId = RepoId(7524);
const OTHER: RepoId = RepoId(7525);

fn repo(id: RepoId, workdir: &Path, open: Loadable<()>) -> RepoState {
    let mut repo = opening_repo_state(id, workdir);
    repo.open = open;
    repo
}

struct Fixture {
    dir: tempfile::TempDir,
    view: gpui::Entity<GitCometView>,
}

impl Fixture {
    /// A window whose user has just initialized a repository.
    fn open<'a>(
        cx: &'a mut gpui::TestAppContext,
        template: &str,
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Rust.gitignore"), template).unwrap();
        let folder = TemplatesFolder(Some(dir.path().to_path_buf()));
        cx.update(|cx| gitcomet_ui_kit::globals::set(cx, folder));
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let fixture = Self { dir, view };
        let workdir = fixture.workdir();
        cx.update(|_, app| {
            fixture
                .view
                .update(app, |view, cx| view.offer_templates_when_open(&workdir, cx));
        });
        (fixture, cx)
    }

    fn workdir(&self) -> PathBuf {
        self.dir.path().join("new")
    }

    fn repo(&self, open: Loadable<()>) -> RepoState {
        repo(NEW, &self.workdir(), open)
    }

    fn push(&self, state: Arc<AppState>, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, app| {
            self.view
                .update(app, |view, cx| push_test_state(view, state, cx));
        });
        cx.run_until_parked();
    }

    fn offers(&self, cx: &mut gpui::VisualTestContext) -> usize {
        cx.update(|_, app| {
            let buttons = self
                .view
                .read(app)
                .toast_host
                .read(app)
                .toast_buttons_for_test();
            let label = ToastAction::AddRepositoryTemplates { repo_id: NEW }.label();
            buttons.iter().filter(|button| button.1 == label).count()
        })
    }
}

fn other(path: &Path) -> Arc<AppState> {
    let repo = repo(OTHER, path, Loadable::Ready(()));
    app_state_with_repo(repo, OTHER)
}

#[gpui::test]
fn a_new_repository_is_offered_templates_once_it_is_open(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, "target/\n");
    fixture.push(
        app_state_with_repo(fixture.repo(Loadable::Loading), NEW),
        cx,
    );
    assert_eq!(fixture.offers(cx), 0, "still opening");
    let opened = app_state_with_repo(fixture.repo(Loadable::Ready(())), NEW);
    fixture.push(Arc::clone(&opened), cx);
    assert_eq!(fixture.offers(cx), 1);

    // The dialog is for the new repository, whichever one is active.
    let mut both = AppState::clone(&opened);
    both.repos
        .push(other(&fixture.dir.path().join("other")).repos[0].clone());
    both.active_repo = Some(OTHER);
    fixture.push(Arc::new(both), cx);
    assert_eq!(fixture.offers(cx), 1);
    let button = cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
        let toasts = fixture.view.read(app).toast_host.read(app);
        toasts.toast_buttons_for_test()[0].0.clone()
    });
    let bounds = cx.debug_bounds(Box::leak(button.into_boxed_str())).unwrap();
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(fixture.offers(cx), 0);
    cx.update(|_, app| {
        let host = fixture.view.read(app).popover_host.read(app);
        assert!(host.is_kind_open(&PopoverKind::repository_templates(NEW)));
    });
}

#[gpui::test]
fn the_offer_goes_with_its_repository(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, "target/\n");
    fixture.push(
        app_state_with_repo(fixture.repo(Loadable::Ready(())), NEW),
        cx,
    );
    assert_eq!(fixture.offers(cx), 1);
    fixture.push(other(&fixture.dir.path().join("other")), cx);
    assert_eq!(fixture.offers(cx), 0);
}

#[gpui::test]
fn nothing_is_offered_without_a_usable_template(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::open(cx, "");
    fixture.push(
        app_state_with_repo(fixture.repo(Loadable::Ready(())), NEW),
        cx,
    );
    assert_eq!(fixture.offers(cx), 0);
}

#[gpui::test]
fn a_repository_that_did_not_open_is_not_offered_templates_later(cx: &mut gpui::TestAppContext) {
    let failed = |fixture: &Fixture| {
        let error = Error::new(ErrorKind::Backend("no".into()));
        app_state_with_repo(fixture.repo(Loadable::Error(error.to_string())), NEW)
    };
    let refused = |fixture: &Fixture| {
        let revision = 1;
        Arc::new(AppState {
            repo_open_failures: Arc::new([(fixture.workdir(), revision)].into_iter().collect()),
            repo_open_failure_revision: revision,
            ..AppState::test_default()
        })
    };
    let left = |fixture: &Fixture| other(&fixture.dir.path().join("other"));
    let cases: [&dyn Fn(&Fixture) -> Arc<AppState>; 3] = [&failed, &refused, &left];
    let (fixture, cx) = Fixture::open(cx, "target/\n");
    for case in cases {
        fixture.push(Arc::new(AppState::test_default()), cx);
        let workdir = fixture.workdir();
        cx.update(|_, app| {
            fixture
                .view
                .update(app, |view, cx| view.offer_templates_when_open(&workdir, cx));
        });
        fixture.push(case(&fixture), cx);
        fixture.push(
            app_state_with_repo(fixture.repo(Loadable::Ready(())), NEW),
            cx,
        );
        assert_eq!(fixture.offers(cx), 0);
    }
}

#[gpui::test]
fn a_repository_an_extension_kept_closed_is_not_offered_templates_later(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_example::review;
    let registry =
        gitcomet_extension_api::Registry::build(vec![Box::new(review::ReviewExtension)]).unwrap();
    cx.update(|app| crate::view::extension_host::install(registry, app));
    let (fixture, cx) = Fixture::open(cx, "target/\n");
    let workdir = fixture.workdir();
    std::fs::create_dir(&workdir).unwrap();
    let marker = workdir.join(review::DENY_MARKER);
    std::fs::write(&marker, "").unwrap();
    let offer = |cx: &mut gpui::VisualTestContext| {
        fixture.push(Arc::new(AppState::test_default()), cx);
        cx.update(|_, app| {
            fixture
                .view
                .update(app, |view, cx| view.offer_templates_when_open(&workdir, cx));
        });
        let opened = app_state_with_repo(fixture.repo(Loadable::Ready(())), NEW);
        fixture.push(opened, cx);
        fixture.offers(cx)
    };
    assert_eq!(offer(cx), 0);
    std::fs::remove_file(&marker).unwrap();
    assert_eq!(offer(cx), 1);
}

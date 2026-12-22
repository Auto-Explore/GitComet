use super::*;
use gitcomet_extension_api::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use test_support::publish_state as publish;

/// What a decorator answers for each repository, set by the test.
type Answers = Rc<RefCell<FxHashMap<RepoId, RepositoryTabStatus>>>;

/// Two decorators on one signal, registered `first` then `second`.
#[derive(Clone, Default)]
struct Decorators {
    first: Answers,
    second: Answers,
    signal: SlotSignal,
    asked: Rc<Cell<usize>>,
}

impl Extension for Decorators {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.tabs").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        for (local, answers) in [("first", &self.first), ("second", &self.second)] {
            let answers = answers.clone();
            let asked = self.asked.clone();
            r.repository_tab_decorator(
                local,
                RepositoryTabDecorator::new(self.signal.clone(), move |context, _| {
                    asked.set(asked.get() + 1);
                    answers.borrow().get(&context.repository.repo_id()).cloned()
                }),
            );
        }
    }
}

fn working(tooltip: &'static str) -> RepositoryTabStatus {
    RepositoryTabStatus::new("icons/refresh.svg", SidebarTone::Accent)
        .pulsing()
        .with_tooltip(tooltip)
}

/// `/tmp/active` selected and `/tmp/other` behind it, both open.
fn tab_state() -> AppState {
    let repo = |id, workdir: &str| {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: workdir.into(),
            },
        );
        repo.open = Loadable::Ready(());
        repo
    };
    AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![repo(1, "/tmp/active"), repo(2, "/tmp/other")],
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    }
}

fn open<'a>(
    decorators: &Decorators,
    cx: &'a mut gpui::TestAppContext,
) -> (Entity<GitCometView>, &'a mut gpui::VisualTestContext) {
    let extension = decorators.clone();
    cx.update(|cx| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(extension)]).unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    GitCometView::open_test_window(cx, store, events)
}

/// Tells the tab strip its decorators' answers moved, as an extension does.
fn answers_moved(
    decorators: &Decorators,
    view: &Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) {
    decorators.signal.bump();
    let host = cx.update(|_, app| view.read(app).extension_window.as_ref().unwrap().host());
    host.notifier().notify(Slot::RepositoryTabs);
    cx.run_until_parked();
    test_support::redraw(cx);
}

/// The tooltip `selector` shows once the pointer rests on it.
fn hovered_tooltip(
    view: &Entity<GitCometView>,
    selector: &'static str,
    cx: &mut gpui::VisualTestContext,
) -> String {
    let target = cx.debug_bounds(selector).expect("the tab is drawn");
    cx.simulate_mouse_move(target.center(), None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    test_support::tooltip_text(cx, view)
        .expect("a tooltip shows")
        .to_string()
}

#[gpui::test]
fn an_extension_status_takes_its_tabs_status_slot_without_moving_the_tab(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    let (view, cx) = open(&decorators, cx);
    publish(&view, tab_state(), cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_none());
    let badge = cx.debug_bounds("repo_tab_initials_2").unwrap();
    let tab = cx.debug_bounds("repo_tab_2").unwrap();
    let label = cx.debug_bounds("repo_tab_label_2").unwrap();

    decorators
        .first
        .borrow_mut()
        .insert(RepoId(2), working("Reviewing"));
    test_support::redraw(cx);
    assert!(
        cx.debug_bounds("repo_tab_status_2").is_none(),
        "nothing is asked again until the signal moves"
    );
    answers_moved(&decorators, &view, cx);

    let status = cx.debug_bounds("repo_tab_status_2").unwrap();
    assert!(
        cx.debug_bounds("repo_tab_initials_2").is_none(),
        "the status stands in place of the badge"
    );
    assert_eq!(status, badge, "in the badge's own slot");
    assert_eq!(cx.debug_bounds("repo_tab_2").unwrap(), tab);
    assert_eq!(cx.debug_bounds("repo_tab_label_2").unwrap(), label);
    assert!(
        cx.debug_bounds("repo_tab_initials_1").is_some()
            && cx.debug_bounds("repo_tab_status_1").is_none(),
        "the other repository's tab keeps its badge"
    );
    let tooltip = hovered_tooltip(&view, "repo_tab_2", cx);
    assert!(
        tooltip.starts_with("Reviewing\n") && tooltip.contains("other"),
        "the status leads the tab's own tooltip: {tooltip}"
    );

    let asked = decorators.asked.get();
    for _ in 0..3 {
        test_support::redraw(cx);
    }
    assert_eq!(decorators.asked.get(), asked, "answers are kept per signal");

    decorators.first.borrow_mut().clear();
    answers_moved(&decorators, &view, cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_none());
    assert_eq!(cx.debug_bounds("repo_tab_initials_2"), Some(badge));
}

#[gpui::test]
fn the_busy_spinner_keeps_the_slot_and_a_status_outranks_the_incoming_count(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    let (view, cx) = open(&decorators, cx);
    let mut state = tab_state();
    state.repos[0].open = Loadable::Loading;
    state.repos[1].incoming = gitcomet_state::model::RepoIncomingState::Current(
        gitcomet_state::model::RepoIncomingSnapshot {
            tracking: gitcomet_core::domain::HeadTracking::Tracking {
                branch: "main".into(),
                upstream: Upstream {
                    remote: "origin".into(),
                    branch: "main".into(),
                },
                divergence: Some(gitcomet_core::domain::UpstreamDivergence {
                    ahead: 0,
                    behind: 3,
                }),
            },
            checked_at: std::time::UNIX_EPOCH,
        },
    );
    publish(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_busy_spinner_1").is_some());
    assert!(cx.debug_bounds("repo_tab_incoming_2").is_some());

    for repo in [RepoId(1), RepoId(2)] {
        decorators
            .first
            .borrow_mut()
            .insert(repo, working("Reviewing"));
    }
    answers_moved(&decorators, &view, cx);
    assert!(
        cx.debug_bounds("repo_tab_busy_spinner_1").is_some()
            && cx.debug_bounds("repo_tab_status_1").is_none(),
        "a busy tab still says so"
    );
    assert!(
        hovered_tooltip(&view, "repo_tab_1", cx).starts_with("Reviewing\n"),
        "and its tooltip still leads with the status"
    );
    assert!(
        cx.debug_bounds("repo_tab_status_2").is_some()
            && cx.debug_bounds("repo_tab_incoming_2").is_none(),
        "the status stands in place of the incoming count"
    );

    state.repos[0].open = Loadable::Ready(());
    publish(&view, state, cx);
    assert!(
        cx.debug_bounds("repo_tab_status_1").is_some()
            && cx.debug_bounds("repo_tab_busy_spinner_1").is_none(),
        "the status is back once the tab is no longer busy"
    );
}

#[gpui::test]
fn a_repository_missing_on_disk_keeps_its_warning_and_tooltip(cx: &mut gpui::TestAppContext) {
    let decorators = Decorators::default();
    decorators
        .first
        .borrow_mut()
        .insert(RepoId(2), working("Reviewing"));
    let (view, cx) = open(&decorators, cx);
    let mut state = tab_state();
    publish(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_some());

    state.repos[1].feedback_mut().missing_on_disk = true;
    publish(&view, state, cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_none());
    assert!(cx.debug_bounds("repo_tab_initials_2").is_none());
    let tooltip = hovered_tooltip(&view, "repo_tab_2", cx);
    assert!(
        tooltip.starts_with("Repository not found!"),
        "the warning's own words lead: {tooltip}"
    );
}

#[gpui::test]
fn of_two_decorators_answering_for_a_repository_the_last_registered_wins(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    decorators
        .first
        .borrow_mut()
        .insert(RepoId(1), working("From the first"));
    decorators
        .first
        .borrow_mut()
        .insert(RepoId(2), working("From the first"));
    decorators
        .second
        .borrow_mut()
        .insert(RepoId(2), working("From the second"));
    let (view, cx) = open(&decorators, cx);
    publish(&view, tab_state(), cx);
    assert!(
        hovered_tooltip(&view, "repo_tab_2", cx).starts_with("From the second\n"),
        "the later registration wins where both answer"
    );
    assert!(
        hovered_tooltip(&view, "repo_tab_1", cx).starts_with("From the first\n"),
        "and an earlier one still answers where the later does not"
    );
}

/// Five repositories side by side, one for each thing a tab can say: work
/// going on, work that waits for the user, work done, work that failed,
/// and nothing. Captured with the plain tab selected, and narrower with a
/// tab that has a status selected.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders repository tab statuses using the native text backend and a GPU"]
fn repo_tab_status_visual_capture() {
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let decorators = Decorators::default();
    let statuses = [
        working("Reviewing"),
        RepositoryTabStatus::new("icons/circle_alert.svg", SidebarTone::Warning)
            .with_tooltip("Review waits for an answer"),
        RepositoryTabStatus::new("icons/circle_check.svg", SidebarTone::Success)
            .with_tooltip("Review finished"),
        RepositoryTabStatus::new("icons/warning.svg", SidebarTone::Danger)
            .with_tooltip("Review stopped early"),
    ];
    let mut state = tab_state();
    state.repos.clear();
    for (id, name) in (1..).zip(["working", "waiting", "finished", "stopped", "plain"]) {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: format!("/tmp/{name}").into(),
            },
        );
        repo.open = Loadable::Ready(());
        state.repos.push(repo);
    }
    for (id, status) in (1..).zip(statuses) {
        decorators.first.borrow_mut().insert(RepoId(id), status);
    }
    let extension = decorators.clone();
    cx.update(|app| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(extension)]).unwrap(),
            app,
        )
    });
    let directory = PathBuf::from(
        std::env::var_os("GITCOMET_TAB_STATUS_CAPTURE_DIR").expect("capture directory"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    for (scene, selected, width) in [("plain-selected", 5, 980.0), ("status-selected", 1, 560.0)] {
        state.active_repo = Some(RepoId(selected));
        let state = Arc::new(state.clone());
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        store.replace_snapshot_for_test(state.clone());
        let handle = cx
            .open_window(gpui::size(px(width), px(360.0)), |window, app| {
                let view = app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx));
                super::super::extension_host::window_opened(&view, app);
                view
            })
            .unwrap();
        for (name, theme) in [
            ("dark", AppTheme::gitcomet_dark()),
            ("light", AppTheme::gitcomet_light()),
        ] {
            handle
                .update(&mut cx, |view, _, cx| {
                    test_support::push_test_state(view, state.clone(), cx);
                    view.set_theme(theme, cx);
                })
                .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(directory.join(format!("tab-status-{scene}-{name}.png")))
                .unwrap();
        }
    }
}

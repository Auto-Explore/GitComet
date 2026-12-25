use super::*;
use gitcomet_extension_api::*;
use gitcomet_ui_kit::test_support::VisualTestContext;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use test_support::publish_state as publish;

/// What a decorator answers for each repository, set by the test.
type Answers = Rc<RefCell<FxHashMap<RepoId, RepositoryTabStatus>>>;

/// Two decorators for each edge on one signal, registered `first`,
/// `trailing_first`, `second`, `trailing_second`.
#[derive(Clone, Default)]
struct Decorators {
    first: Answers,
    second: Answers,
    trailing_first: Answers,
    trailing_second: Answers,
    signal: SlotSignal,
    asked: Rc<Cell<usize>>,
}

impl Extension for Decorators {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.tabs").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        for (local, answers, edge) in [
            ("first", &self.first, RepositoryTabEdge::Leading),
            (
                "trailing-first",
                &self.trailing_first,
                RepositoryTabEdge::Trailing,
            ),
            ("second", &self.second, RepositoryTabEdge::Leading),
            (
                "trailing-second",
                &self.trailing_second,
                RepositoryTabEdge::Trailing,
            ),
        ] {
            let answers = answers.clone();
            let asked = self.asked.clone();
            let decorator = RepositoryTabDecorator::new(self.signal.clone(), move |context, _| {
                asked.set(asked.get() + 1);
                answers.borrow().get(&context.repository.repo_id()).cloned()
            });
            r.repository_tab_decorator(
                local,
                match edge {
                    RepositoryTabEdge::Leading => decorator,
                    RepositoryTabEdge::Trailing => decorator.trailing(),
                },
            );
        }
    }
}

fn working(tooltip: &'static str) -> RepositoryTabStatus {
    RepositoryTabStatus::new("icons/refresh.svg", SidebarTone::Accent)
        .pulsing()
        .with_tooltip(tooltip)
}

fn flagged(tooltip: &'static str) -> RepositoryTabStatus {
    RepositoryTabStatus::new("icons/circle_alert.svg", SidebarTone::Warning).with_tooltip(tooltip)
}

/// An open repository at `workdir`.
fn ready(id: u64, workdir: &str) -> RepoState {
    let mut repo = RepoState::new_opening(
        RepoId(id),
        RepoSpec {
            workdir: workdir.into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo
}

/// `/tmp/active` selected and `/tmp/other` behind it, both open.
fn tab_state() -> AppState {
    AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![ready(1, "/tmp/active"), ready(2, "/tmp/other")],
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    }
}

/// As a terminal open in `repo`, which its tab says with a glyph of its own.
fn open_terminal(view: &Entity<GitCometView>, repo: RepoId, cx: &mut VisualTestContext) {
    cx.update(|_, app| {
        let bar = view.read(app).repo_tabs_bar.clone();
        bar.update(app, |bar, cx| {
            bar.set_open_terminal_repo_ids(FxHashSet::from_iter([repo]), cx)
        });
    });
    test_support::redraw(cx);
}

/// The side of the box a tab keeps for a status, and the gap ahead of one
/// at the trailing edge.
const STATUS_BOX: f32 = components::REPOSITORY_BADGE_SIZE_PX;
const TRAILING_GAP: f32 = 6.0;

fn open<'a>(
    decorators: &Decorators,
    cx: &'a mut gpui::TestAppContext,
) -> (Entity<GitCometView>, &'a mut VisualTestContext) {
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
fn answers_moved(decorators: &Decorators, view: &Entity<GitCometView>, cx: &mut VisualTestContext) {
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
    cx: &mut VisualTestContext,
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
fn the_busy_spinner_keeps_the_slot_and_a_status_outranks_the_tracking_mark(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    let (view, cx) = open(&decorators, cx);
    let mut state = tab_state();
    state.repos[0].open = Loadable::Loading;
    state.repos[1].tracking = gitcomet_state::model::RepoTrackingState::Current(
        gitcomet_state::model::RepoTrackingSnapshot {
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
    assert!(cx.debug_bounds("repo_tab_tracking_2").is_some());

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
            && cx.debug_bounds("repo_tab_tracking_2").is_none(),
        "the status stands in place of the tracking mark"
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
    decorators
        .trailing_first
        .borrow_mut()
        .insert(RepoId(2), flagged("Flagged"));
    let (view, cx) = open(&decorators, cx);
    let mut state = tab_state();
    publish(&view, state.clone(), cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_some());
    assert!(cx.debug_bounds("repo_tab_trailing_status_2").is_some());

    state.repos[1].feedback_mut().missing_on_disk = true;
    publish(&view, state, cx);
    assert!(cx.debug_bounds("repo_tab_status_2").is_none());
    assert!(
        cx.debug_bounds("repo_tab_trailing_status_2").is_none(),
        "neither edge shows for a repository that is gone"
    );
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

#[gpui::test]
fn a_trailing_status_follows_the_name_and_widens_a_tab_past_the_minimum(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    let (view, cx) = open(&decorators, cx);
    cx.simulate_resize(gpui::size(px(1400.0), px(900.0)));
    let mut state = tab_state();
    state
        .repos
        .push(ready(3, "/tmp/a-repository-with-a-long-name"));
    publish(&view, state, cx);
    open_terminal(&view, RepoId(3), cx);
    let minimum = px(components::Tab::MIN_WIDTH_PX);
    let tab = cx.debug_bounds("repo_tab_3").unwrap();
    assert!(
        tab.size.width > minimum,
        "its name puts it past the minimum"
    );
    assert_eq!(cx.debug_bounds("repo_tab_2").unwrap().size.width, minimum);
    let badge = cx.debug_bounds("repo_tab_initials_3").unwrap();
    let label = cx.debug_bounds("repo_tab_label_3").unwrap();
    let terminal = cx.debug_bounds("repo_tab_terminal_3").unwrap();

    for repo in [RepoId(2), RepoId(3)] {
        decorators
            .trailing_first
            .borrow_mut()
            .insert(repo, flagged("Flagged"));
    }
    answers_moved(&decorators, &view, cx);

    let widened = cx.debug_bounds("repo_tab_3").unwrap();
    let trailing = cx.debug_bounds("repo_tab_trailing_status_3").unwrap();
    assert_eq!(trailing.size, gpui::size(px(STATUS_BOX), px(STATUS_BOX)));
    assert_eq!(widened.left(), tab.left());
    assert_eq!(
        widened.size.width,
        tab.size.width + px(TRAILING_GAP + STATUS_BOX),
        "the tab grows by the gap and the box"
    );
    assert_eq!(
        cx.debug_bounds("repo_tab_initials_3"),
        Some(badge),
        "the badge stays, where it was"
    );
    assert_eq!(cx.debug_bounds("repo_tab_label_3"), Some(label));
    assert_eq!(cx.debug_bounds("repo_tab_terminal_3"), Some(terminal));
    assert_eq!(
        trailing.left(),
        terminal.right() + px(TRAILING_GAP),
        "after the tab's own terminal glyph"
    );
    assert!(trailing.right() <= widened.right());

    let short = cx.debug_bounds("repo_tab_2").unwrap();
    let short_trailing = cx.debug_bounds("repo_tab_trailing_status_2").unwrap();
    assert_eq!(
        short.size.width, minimum,
        "a tab under the minimum has the room already"
    );
    assert!(short_trailing.right() <= short.right());

    let tooltip = hovered_tooltip(&view, "repo_tab_3", cx);
    assert!(
        tooltip.starts_with("Flagged\n"),
        "its line leads the tab's own tooltip: {tooltip}"
    );
}

#[gpui::test]
fn each_edge_takes_its_own_last_registered_answer_and_the_spinner_only_the_leading(
    cx: &mut gpui::TestAppContext,
) {
    let decorators = Decorators::default();
    for repo in [RepoId(1), RepoId(2)] {
        decorators
            .first
            .borrow_mut()
            .insert(repo, working("Reviewing"));
        decorators
            .trailing_first
            .borrow_mut()
            .insert(repo, flagged("From the first trailing"));
    }
    decorators
        .trailing_second
        .borrow_mut()
        .insert(RepoId(2), flagged("From the second trailing"));
    let (view, cx) = open(&decorators, cx);
    let mut state = tab_state();
    state.repos[0].open = Loadable::Loading;
    publish(&view, state, cx);

    assert!(
        cx.debug_bounds("repo_tab_status_2").is_some()
            && cx.debug_bounds("repo_tab_trailing_status_2").is_some(),
        "a later trailing decorator leaves the leading status alone"
    );
    let tooltip = hovered_tooltip(&view, "repo_tab_2", cx);
    assert!(
        tooltip.starts_with("Reviewing\nFrom the second trailing\n"),
        "the leading line, then the last registered trailing one: {tooltip}"
    );

    assert!(
        cx.debug_bounds("repo_tab_busy_spinner_1").is_some()
            && cx.debug_bounds("repo_tab_status_1").is_none(),
        "a busy tab's spinner keeps the leading slot"
    );
    assert!(
        cx.debug_bounds("repo_tab_trailing_status_1").is_some(),
        "and leaves the trailing edge alone"
    );
    assert!(
        hovered_tooltip(&view, "repo_tab_1", cx)
            .starts_with("Reviewing\nFrom the first trailing\n"),
        "an earlier trailing decorator answers where the later does not"
    );
}

#[gpui::test]
fn a_crowded_named_worktree_tab_keeps_its_trailing_icon_whole_and_inside(
    cx: &mut gpui::TestAppContext,
) {
    let worktree = "/work/a-worktree-folder-with-a-long-name";
    cx.update(|app| {
        repository_names::saved(
            &gitcomet_state::store::repository_settings::RepositorySettingsTarget {
                key: gitcomet_state::model::RepositoryKey::CommonDir("/work/project/.git".into()),
                workdir: worktree.into(),
                linked: true,
                custom_name: Some("Parser fix".into()),
            },
            app,
        );
    });
    let decorators = Decorators::default();
    decorators
        .trailing_first
        .borrow_mut()
        .insert(RepoId(1), flagged("Flagged"));
    let (view, cx) = open(&decorators, cx);
    cx.simulate_resize(gpui::size(px(640.0), px(700.0)));
    let mut state = tab_state();
    state.repos = (1..=8)
        .map(|id| match id {
            1 => ready(id, worktree),
            _ => ready(id, &format!("/tmp/repository-number-{id}")),
        })
        .collect();
    publish(&view, state, cx);
    open_terminal(&view, RepoId(1), cx);

    let tab = cx.debug_bounds("repo_tab_1").unwrap();
    assert_eq!(
        tab.size.width,
        px(components::Tab::MIN_WIDTH_PX),
        "the strip is full, so the tab is as narrow as tabs get"
    );
    assert!(
        cx.debug_bounds("repo_tab_checkout_1").is_some(),
        "a named worktree also shows its folder"
    );
    let terminal = cx.debug_bounds("repo_tab_terminal_1").unwrap();
    let trailing = cx.debug_bounds("repo_tab_trailing_status_1").unwrap();
    assert_eq!(trailing.size, gpui::size(px(STATUS_BOX), px(STATUS_BOX)));
    assert_eq!(terminal.size.width, px(STATUS_BOX));
    assert!(
        terminal.right() <= trailing.left() && trailing.right() <= tab.right(),
        "the name and the folder give up the room, the icons keep theirs: \
         {terminal:?} {trailing:?} {tab:?}"
    );
}

/// Five repositories side by side, one for each thing a tab can say: work
/// going on, work that waits for the user, work done, work that failed,
/// and nothing. The finished and the plain tab also carry a trailing
/// status. Captured with the plain tab selected and room for every tab,
/// and crowded with the tab that has both statuses selected.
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
    for id in [3, 5] {
        decorators
            .trailing_first
            .borrow_mut()
            .insert(RepoId(id), flagged("Flagged"));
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
    for (scene, selected, width) in [("plain-selected", 5, 1240.0), ("status-selected", 3, 700.0)] {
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

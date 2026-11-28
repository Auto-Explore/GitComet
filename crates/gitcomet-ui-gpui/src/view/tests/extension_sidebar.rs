use super::*;
use gitcomet_extension_api::*;
use std::cell::Cell;
use std::rc::Rc;

struct Deploys {
    clicks: Rc<Cell<usize>>,
    double_clicks: Rc<Cell<usize>>,
}

impl Extension for Deploys {
    fn id(&self) -> ExtensionId {
        ExtensionId::new("com.example.deploys").unwrap()
    }

    fn register(&self, r: &mut Registrar) {
        let clicks = self.clicks.clone();
        let double_clicks = self.double_clicks.clone();
        r.sidebar_provider(
            "deploys",
            SidebarProvider::new(SlotSignal::default(), move |_, _| {
                let clicks = clicks.clone();
                let double_clicks = double_clicks.clone();
                let preview = SidebarRow::new(
                    "preview",
                    "preview",
                    HostedAction::new("Open", move |_| clicks.set(clicks.get() + 1)),
                )
                .with_trailing(SidebarSpan::text("live", SidebarTone::Success))
                .with_tooltip("Preview deploy")
                .with_secondary_action(HostedAction::new("Redeploy", move |_| {
                    double_clicks.set(double_clicks.get() + 1)
                }))
                .with_detail(
                    SidebarLine::new()
                        .with(SidebarSpan::text("main", SidebarTone::Secondary))
                        .with(SidebarSpan::time(
                            std::time::SystemTime::now() - std::time::Duration::from_secs(120),
                        )),
                );
                let plain = SidebarRow::new("plain", "plain", HostedAction::new("Open", |_| {}));
                vec![
                    SidebarSectionRows::new("deploys", "Deploys", vec![preview, plain])
                        .with_placement(SidebarPlacement::Before(BuiltinSection::LocalBranches)),
                ]
            }),
        );
    }
}

#[gpui::test]
fn contributed_rows_draw_two_lines_and_run_their_click_actions(cx: &mut gpui::TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let double_clicks = Rc::new(Cell::new(0));
    cx.update(|cx| {
        super::super::extension_host::install(
            Registry::build(vec![Box::new(Deploys {
                clicks: clicks.clone(),
                double_clicks: double_clicks.clone(),
            })])
            .unwrap(),
            cx,
        )
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|w, cx| GitCometView::new(store, events, None, w, cx));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/extension-sidebar".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        git_runtime: available_git_runtime_state(),
        ..AppState::test_default()
    });
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            test_support::push_test_state(view, state, cx)
        });
        extension_host::window_opened(&view, cx);
    });
    cx.run_until_parked();
    test_support::redraw(cx);

    let header = cx
        .debug_bounds("sidebar_contribution_header_0")
        .expect("the placed section's header");
    let two_line = cx
        .debug_bounds("sidebar_contribution_0_0")
        .expect("the two-line row");
    let detail = cx
        .debug_bounds("sidebar_contribution_detail_0_0")
        .expect("its detail line");
    let one_line = cx
        .debug_bounds("sidebar_contribution_0_1")
        .expect("the one-line row");
    let local_ix = cx.update(|_, app| {
        let pane = view.read(app).sidebar_pane.clone();
        pane.update(app, |pane, _| {
            pane.branch_sidebar_presentation_cached()
                .unwrap()
                .rows
                .iter()
                .position(|row| {
                    matches!(
                        row,
                        BranchSidebarRow::SectionHeader {
                            section: crate::view::branch_sidebar::BranchSection::Local,
                            ..
                        }
                    )
                })
                .expect("the local branches header")
        })
    });
    let local = cx
        .debug_bounds(format!("sidebar_header_icon_{local_ix}").leak())
        .expect("the local header's icon");
    assert!(header.bottom() <= two_line.top());
    assert_eq!(one_line.top(), two_line.bottom());
    assert_eq!(
        two_line.size.height,
        header.size.height + detail.size.height
    );
    assert!(two_line.top() < detail.top() && detail.bottom() <= two_line.bottom());
    assert!(
        one_line.bottom() <= local.top(),
        "placed before the local branches"
    );

    // A double click is a click, then a second press with a click count of
    // two: the first runs the action, the second the secondary one.
    cx.simulate_click(two_line.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!((clicks.get(), double_clicks.get()), (1, 0));
    let at = two_line.center();
    cx.simulate_event(MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!((clicks.get(), double_clicks.get()), (1, 1));
}

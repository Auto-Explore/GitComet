use super::*;
use gitcomet_extension_api::{
    SidePanelHandle, SidePanelOwner, SidePanelPlacement, SidePanelRequest,
};
use gitcomet_ui_kit::test_support::VisualTestContext;
use gpui::{MouseButton, point, size};

const ONE: &str = "side_panel_com.example.probe/notes";
const TWO: &str = "side_panel_com.example.review/tasks";
const DIFF: &str = "side_panel_history_diff";

fn notes() -> ContributionId {
    probe("notes")
}

fn tasks() -> ContributionId {
    review::extension_id().contribution("tasks").unwrap()
}

fn panel(
    opened: &mut Opened<'_>,
    feature: ContributionId,
    owner: SidePanelOwner,
) -> SidePanelHandle {
    opened.cx.update(|_, app| {
        let request = SidePanelRequest::new(
            feature,
            owner,
            SidePanelPlacement::RightEdge,
            app.new(|_| gpui::Empty).into(),
        );
        opened
            .host
            .open_side_panel(&opened.repository, request, app)
            .unwrap()
    })
}

fn drag(cx: &mut VisualTestContext, selector: &'static str, delta: f32) {
    let origin = cx.debug_bounds(selector).unwrap().center();
    let end = point(origin.x + px(delta), origin.y);
    cx.simulate_mouse_down(origin, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(
        point(origin.x + px(delta / 2.), origin.y),
        Some(MouseButton::Left),
        Default::default(),
    );
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    settle(cx);
}

#[gpui::test]
fn a_tab_switch_preserves_the_order_at_a_shared_edge(cx: &mut gpui::TestAppContext) {
    let mut first = repo(RepoId(1), "/tmp/first-edge");
    first.diff_state.diff_target =
        Some(DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged));
    let repos = vec![first, repo(RepoId(2), "/tmp/next-edge")];
    let mut opened = open(cx, state(repos.clone(), RepoId(1)));
    opened.cx.simulate_resize(size(px(2300.), px(900.)));
    opened.cx.update(|_, app| {
        opened.view.update(app, |view, cx| {
            view.set_diff_placement(DiffPlacement::Side(SidePanelPlacement::RightEdge), cx);
        });
    });
    settle(opened.cx);
    assert!(opened.drawn(DIFF));
    panel(
        &mut opened,
        notes(),
        SidePanelOwner::View(ViewTarget::History),
    );
    settle(opened.cx);
    let bounds = |cx: &mut VisualTestContext| [ONE, DIFF].map(|id| cx.debug_bounds(id).unwrap());
    let original = bounds(opened.cx);
    assert_eq!(original[0].right(), original[1].left());
    opened.push(state(repos.clone(), RepoId(2)));
    assert!(!opened.drawn(ONE) && !opened.drawn(DIFF));
    opened.push(state(repos, RepoId(1)));
    assert_eq!(bounds(opened.cx), original);
}

#[gpui::test]
fn reopening_the_same_repository_id_drops_its_old_panels(cx: &mut gpui::TestAppContext) {
    let initial = || state(vec![repo(RepoId(1), "/tmp/reopened-edge")], RepoId(1));
    let mut opened = open(cx, initial());
    let handle = panel(
        &mut opened,
        notes(),
        SidePanelOwner::View(ViewTarget::History),
    );
    settle(opened.cx);
    assert!(opened.drawn(ONE));
    opened.push(initial());
    assert!(!opened.drawn(ONE));
    opened.cx.update(|_, app| {
        assert_eq!(handle.placement(app), None);
        assert_eq!(
            handle.move_to(SidePanelPlacement::SplitLeft, app),
            Err(HostError::PanelClosed)
        );
    });
}

#[gpui::test]
fn separate_extensions_and_a_diff_can_share_one_edge_and_move_independently(
    cx: &mut gpui::TestAppContext,
) {
    let mut repo = repo(RepoId(1), "/tmp/side-by-side");
    repo.diff_state.diff_target = Some(DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged));
    let mut opened = open(cx, state(vec![repo], RepoId(1)));
    opened.cx.simulate_resize(size(px(2750.), px(900.)));
    let owner = SidePanelOwner::View(ViewTarget::History);
    let first = panel(&mut opened, notes(), owner.clone());
    let second = panel(&mut opened, tasks(), owner);
    opened.cx.update(|_, app| {
        opened.view.update(app, |view, cx| {
            view.set_diff_placement(DiffPlacement::Side(SidePanelPlacement::RightEdge), cx);
        })
    });
    settle(opened.cx);
    let cx = &mut *opened.cx;
    let bounds = |cx: &mut VisualTestContext, selector| cx.debug_bounds(selector).unwrap();
    let original = [DIFF, TWO, ONE].map(|id| bounds(cx, id));
    let details = bounds(cx, "details_pane");
    let canvas = bounds(cx, "repository_canvas");
    assert_eq!(details.right() + px(1.), original[0].left());
    for adjacent in original.windows(2) {
        assert_eq!(adjacent[0].right(), adjacent[1].left());
    }
    drag(cx, "side_panel_divider_com.example.probe/notes", -60.);
    assert_eq!(bounds(cx, TWO).size, original[1].size);
    assert_eq!(bounds(cx, DIFF).size, original[0].size);
    assert_eq!(bounds(cx, ONE).size.width, original[2].size.width + px(60.));
    assert_eq!(bounds(cx, "details_pane").size, details.size);
    assert_eq!(
        bounds(cx, "repository_canvas").size.width,
        canvas.size.width - px(60.)
    );
    let background = panel(
        &mut opened,
        notes(),
        SidePanelOwner::CanvasOverlay(overlay()),
    );
    settle(opened.cx);
    let cx = &mut *opened.cx;
    assert_eq!(bounds(cx, TWO).size, original[1].size);
    cx.update(|_, app| background.close(app));
    settle(cx);
    assert_eq!(bounds(cx, TWO).size, original[1].size);
    drag(cx, "side_panel_divider_com.example.review/tasks", 40.);
    let widths = [TWO, ONE].map(|id| bounds(cx, id).size.width);
    cx.update(|_, app| {
        for (feature, width) in [(tasks(), widths[0]), (notes(), widths[1])] {
            let layout = opened.host.side_panel_layout(&feature, app).unwrap();
            let saved = layout.width(SidePanelPlacement::RightEdge).unwrap();
            assert!((px(saved as f32) - width).abs() <= px(1.));
        }
    });
    for placement in SidePanelPlacement::ALL {
        cx.update(|_, app| {
            first.move_to(placement, app).unwrap();
            assert_eq!(first.placement(app), Some(placement));
            assert_eq!(second.placement(app), Some(SidePanelPlacement::RightEdge));
        });
        settle(cx);
        assert!(bounds(cx, ONE).size.width > px(0.));
        assert!((bounds(cx, TWO).size.width - widths[0]).abs() <= px(1.));
        if placement == SidePanelPlacement::RightEdge {
            assert!((bounds(cx, ONE).size.width - widths[1]).abs() <= px(1.));
        }
    }
    cx.update(|_, app| first.close(app));
    settle(cx);
    assert!(cx.debug_bounds(ONE).is_none());
    assert!(cx.debug_bounds(TWO).is_some());
    assert!(cx.debug_bounds(DIFF).is_some());
}

#[gpui::test]
fn panel_visibility_follows_the_owning_view_overlay_and_repository_lifetime(
    cx: &mut gpui::TestAppContext,
) {
    let pair = vec![
        repo(RepoId(1), "/tmp/panel-a"),
        repo(RepoId(2), "/tmp/panel-b"),
    ];
    let mut opened = open(cx, state(pair.clone(), RepoId(1)));
    let id = review::extension_id().contribution("review").unwrap();
    let view = panel(
        &mut opened,
        notes(),
        SidePanelOwner::View(ViewTarget::Extension(id)),
    );
    let covered = panel(
        &mut opened,
        tasks(),
        SidePanelOwner::CanvasOverlay(overlay()),
    );
    settle(opened.cx);
    assert!(!opened.drawn(ONE) && !opened.drawn(TWO));
    click_debug_selector(opened.cx, "repository_view_0");
    settle(opened.cx);
    assert!(opened.drawn(ONE) && !opened.drawn(TWO));
    opened.show();
    assert!(!opened.drawn(ONE) && opened.drawn(TWO));
    opened.hide();
    assert!(opened.drawn(ONE) && !opened.drawn(TWO));
    opened.show();
    opened.push(state(pair.clone(), RepoId(2)));
    assert!(!opened.drawn(ONE) && !opened.drawn(TWO));
    opened.push(state(pair.clone(), RepoId(1)));
    assert!(opened.drawn(TWO));
    opened.cx.update(|_, app| {
        opened
            .host
            .drop_canvas_overlay(&opened.repository, &overlay(), app)
            .unwrap();
        assert_eq!(covered.placement(app), None);
    });
    settle(opened.cx);
    assert!(opened.drawn(ONE));
    opened.push(state(vec![pair[1].clone()], RepoId(2)));
    opened.cx.update(|_, app| {
        assert_eq!(view.placement(app), None);
        assert_eq!(
            view.move_to(SidePanelPlacement::SplitLeft, app),
            Err(HostError::PanelClosed)
        );
        assert!(matches!(
            opened.host.open_history_diff(
                &opened.repository,
                DiffTarget::working_tree("f".into(), DiffArea::Unstaged),
                None,
                app
            ),
            Err(HostError::RepositoryClosed)
        ));
    });
}

#[gpui::test]
fn escape_in_a_snapshot_panel_leaves_history_and_its_diff_alone(cx: &mut gpui::TestAppContext) {
    let mut repo = repo(RepoId(1), "/tmp/side-escape");
    let target = DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged);
    repo.diff_state.diff_target = Some(target.clone());
    let opened = open(cx, state(vec![repo], RepoId(1)));
    let pane = opened.cx.update(|_, app| {
        crate::app::bind_app_keys_for_test(app);
        let options = DiffPaneOptions {
            policy: gitcomet_extension_api::DiffPanePolicy::read_only(),
            ..DiffPaneOptions::default()
        };
        let pane = opened
            .host
            .create_snapshot_pane(DiffSnapshot::new("notes.txt", "a\n", "b\n"), options, app)
            .unwrap();
        let request = SidePanelRequest::new(
            notes(),
            SidePanelOwner::View(ViewTarget::History),
            SidePanelPlacement::LeftEdge,
            pane.view(),
        );
        opened
            .host
            .open_side_panel(&opened.repository, request, app)
            .unwrap();
        pane
    });
    settle(opened.cx);
    let focus = opened.cx.update(|window, app| {
        pane.focus(window, app);
        window.focused(app).unwrap()
    });
    opened.cx.simulate_keystrokes("escape");
    settle(opened.cx);
    opened.cx.update(|window, app| {
        let root = opened.view.read(app);
        assert!(focus.is_focused(window));
        assert_eq!(
            root.store.snapshot().repos[0]
                .diff_state
                .diff_target
                .as_ref(),
            Some(&target)
        );
    });
}

#[gpui::test]
fn a_hosted_diff_keeps_its_view_and_shortcuts_while_moving_between_sides(
    cx: &mut gpui::TestAppContext,
) {
    let mut repo = repo(RepoId(1), "/tmp/side-diff");
    repo.diff_state.diff_target = Some(DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged));
    let mut opened = open(cx, state(vec![repo], RepoId(1)));
    opened.show();
    let (pane, panel) = opened.cx.update(|_, app| {
        let pane = opened
            .host
            .create_snapshot_pane(
                DiffSnapshot::new("notes.txt", "a\n", "b\n"),
                DiffPaneOptions::default(),
                app,
            )
            .unwrap();
        let request = SidePanelRequest::new(
            notes(),
            SidePanelOwner::CanvasOverlay(overlay()),
            SidePanelPlacement::SplitLeft,
            pane.view(),
        );
        let panel = opened
            .host
            .open_side_panel(&opened.repository, request, app)
            .unwrap();
        let duplicate = SidePanelRequest::new(
            tasks(),
            SidePanelOwner::CanvasOverlay(overlay()),
            SidePanelPlacement::RightEdge,
            pane.view(),
        );
        assert!(matches!(
            opened
                .host
                .open_side_panel(&opened.repository, duplicate, app),
            Err(HostError::InvalidRequest(_))
        ));
        (pane, panel)
    });
    let target = |opened: &mut Opened<'_>| {
        opened.cx.update(|window, app| {
            let root = opened.view.read(app);
            root.diff_shortcut_target(window, app)
                .map(|target| target.entity_id())
        })
    };
    let primary = test_support::diff_renderer(opened.cx, &opened.view);
    let history = primary.entity_id();
    settle(opened.cx);
    let renderer = target(&mut opened).unwrap();
    assert_ne!(renderer, history);
    for placement in SidePanelPlacement::ALL {
        opened.cx.update(|window, app| {
            panel.move_to(placement, app).unwrap();
            pane.focus(window, app);
        });
        settle(opened.cx);
        assert_eq!(target(&mut opened), Some(renderer));
        assert!(opened.drawn("example_review_overlay") && opened.drawn(ONE));
    }
    opened.hide();
    assert_eq!(target(&mut opened), Some(history));
    assert!(
        opened
            .cx
            .update(|window, app| { primary.read(app).diff_panel_focus_handle.is_focused(window) })
    );
    opened.show();
    assert_eq!(target(&mut opened), Some(renderer));
    opened.cx.update(|window, app| pane.focus(window, app));
    settle(opened.cx);
    opened.cx.update(|_, app| {
        opened
            .host
            .drop_canvas_overlay(&opened.repository, &overlay(), app)
            .unwrap()
    });
    settle(opened.cx);
    assert_eq!(target(&mut opened), Some(history));
    assert!(
        opened
            .cx
            .update(|window, app| { primary.read(app).diff_panel_focus_handle.is_focused(window) })
    );
    assert_eq!(opened.cx.update(|_, app| panel.placement(app)), None);
    opened.show();
    assert_eq!(target(&mut opened), None);
}

#[gpui::test]
fn a_history_extension_panel_has_its_own_keyboard_scope_and_releases_focus_on_close(
    cx: &mut gpui::TestAppContext,
) {
    let opened = open(
        cx,
        state(vec![repo(RepoId(1), "/tmp/side-keys")], RepoId(1)),
    );
    struct Notes {
        focus: gpui::FocusHandle,
        page: &'static str,
    }
    impl Render for Notes {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let page = self.page;
            div()
                .size_full()
                .track_focus(&self.focus)
                .child(div().size_full().debug_selector(move || page.to_owned()))
        }
    }
    let (handle, content) = opened.cx.update(|_, app| {
        let content = app.new(|cx| Notes {
            focus: cx.focus_handle(),
            page: "notes_list",
        });
        let request = SidePanelRequest::new(
            notes(),
            SidePanelOwner::View(ViewTarget::History),
            SidePanelPlacement::RightEdge,
            content.clone().into(),
        )
        .with_focus(content.read(app).focus.clone());
        (
            opened
                .host
                .open_side_panel(&opened.repository, request, app)
                .unwrap(),
            content,
        )
    });
    let view = &opened.view;
    let history = opened.cx.update(|window, app| {
        crate::app::bind_app_keys_for_test(app);
        handle.move_to(SidePanelPlacement::SplitRight, app).unwrap();
        let history = view
            .read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .history_panel_focus_handle
            .clone();
        window.focus(&history, app);
        history
    });
    settle(opened.cx);
    opened.cx.simulate_keystrokes("f6");
    settle(opened.cx);
    let bounds = opened.cx.debug_bounds("notes_list").unwrap();
    opened.cx.update(|_, app| {
        content.update(app, |notes, cx| {
            notes.page = "note_editor";
            cx.notify();
        });
    });
    settle(opened.cx);
    assert!(opened.cx.debug_bounds("notes_list").is_none());
    assert_eq!(opened.cx.debug_bounds("note_editor"), Some(bounds));
    opened.cx.update(|window, app| {
        assert_eq!(handle.placement(app), Some(SidePanelPlacement::SplitRight));
        let root = view.read(app);
        let owner = root.panel_owner().unwrap();
        let panel = root
            .repositories
            .side_panels
            .read(app)
            .visible(owner)
            .next()
            .unwrap()
            .1;
        assert!(panel.focus.contains_focused(window, app));
        assert!(content.read(app).focus.is_focused(window));
        assert!(root.diff_shortcut_target(window, app).is_none());
        handle.close(app);
    });
    settle(opened.cx);
    assert!(opened.cx.update(|window, _| history.is_focused(window)));
    opened.cx.simulate_keystrokes("shift-f6");
    settle(opened.cx);
    assert!(opened.cx.update(|window, app| {
        view.read(app)
            .sidebar_pane
            .read(app)
            .sidebar_focus
            .contains_focused(window, app)
    }));
}

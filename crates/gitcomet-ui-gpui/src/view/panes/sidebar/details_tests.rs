//! A click on an item row opens its details under it; these drive the real
//! sidebar with simulated pointer input.

use super::*;
use crate::view::sidebar_details::DetailsToggle;
use crate::view::test_support::{self, TestBackend};
use gitcomet_core::domain::{StashEntry, Tag};
use gitcomet_ui_kit::test_support::{SceneCapture, TestWindows as _, VisualTestContext};

fn stash_id(index: usize) -> CommitId {
    CommitId(format!("c0ffee{index}").into())
}

fn details_fixture() -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(2);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.stashes = Loadable::Ready(Arc::new(
        (0..3)
            .map(|index| StashEntry {
                index,
                id: stash_id(index),
                message: format!("On main: stash {index}").into(),
                created_at: None,
            })
            .collect(),
    ));
    repo.tags = Loadable::Ready(Arc::new(vec![Tag {
        name: "v1".into(),
        target: CommitId("7a9".into()),
        created: None,
    }]));
    state
}

type Opened<'a> = (
    AppStore,
    Entity<GitCometView>,
    Entity<SidebarPaneView>,
    &'a mut VisualTestContext,
);

fn open_sidebar(cx: &mut gpui::TestAppContext) -> Opened<'_> {
    open_with_state(cx, details_fixture())
}

pub(super) fn open_with_state(cx: &mut gpui::TestAppContext, state: Arc<AppState>) -> Opened<'_> {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.replace_snapshot_for_test(state.clone());
    let (view, cx) =
        cx.open_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx);
            view.set_sidebar_collapsed(false, cx);
        })
    });
    cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
    test_support::redraw(cx);
    let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
    (store, view, pane, cx)
}

pub(super) fn rows(
    pane: &Entity<SidebarPaneView>,
    cx: &mut VisualTestContext,
) -> SidebarPresentation {
    cx.update(|_, app| pane.update(app, |pane, _| pane.branch_sidebar_presentation_cached()))
        .expect("the branch list is built")
}

fn stash_ix(pane: &Entity<SidebarPaneView>, cx: &mut VisualTestContext, index: usize) -> usize {
    rows(pane, cx)
        .rows
        .iter()
        .position(
            |row| matches!(row, BranchSidebarRow::StashItem { stash, .. } if stash.index == index),
        )
        .expect("the stash is listed")
}

fn branch_ix(
    pane: &Entity<SidebarPaneView>,
    cx: &mut VisualTestContext,
    branch: &BranchMenuTarget,
) -> usize {
    rows(pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::Branch { target, .. } if target == branch))
        .expect("the branch is listed")
}

/// Whether the row after `ix` is its details.
pub(super) fn has_details(
    pane: &Entity<SidebarPaneView>,
    cx: &mut VisualTestContext,
    ix: usize,
) -> bool {
    matches!(
        rows(pane, cx).rows.get(ix + 1),
        Some(BranchSidebarRow::ItemDetails { .. })
    )
}

pub(super) fn bounds(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.leak())
}

pub(super) fn stash_row(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    bounds(cx, format!("stash_sidebar_row_{index}")).expect("the stash row is painted")
}

pub(super) fn click(cx: &mut VisualTestContext, at: Point<Pixels>, click_count: usize) {
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: gpui::Modifiers::default(),
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        modifiers: gpui::Modifiers::default(),
        button: MouseButton::Left,
        click_count,
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

/// Every action bumps it, so a change counts an action run.
fn ops_rev(store: &AppStore) -> u64 {
    store.snapshot().repos[0].ops_rev
}

/// The commit the history was last asked to reveal, once the store has it.
pub(super) fn revealed(store: &AppStore, id: &CommitId) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if store.snapshot().repos[0]
            .history_state
            .reveal_target
            .as_ref()
            == Some(id)
        {
            return true;
        }
        if std::time::Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[gpui::test]
fn a_click_opens_the_details_under_the_row_and_still_reveals_its_commit(
    cx: &mut gpui::TestAppContext,
) {
    let (store, _view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 0);
    let row = stash_row(cx, 0);
    assert!(!has_details(&pane, cx, ix));

    click(cx, row.center(), 1);
    assert!(has_details(&pane, cx, ix), "the click opens the details");
    assert_eq!(stash_row(cx, 0), row, "the row stays where it was");
    let details = bounds(cx, format!("sidebar_item_details_{}", ix + 1)).expect("details drawn");
    assert_eq!(details.top(), row.bottom(), "they open right under the row");
    assert!(
        revealed(&store, &stash_id(0)),
        "and the click reveals as before"
    );

    // The next stash moved down by exactly the details' height.
    let next = stash_row(cx, 1);
    assert_eq!(next.top(), details.bottom());
}

#[gpui::test]
fn a_click_on_an_open_rows_line_folds_its_details(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 0);
    let row = stash_row(cx, 0);
    let next = stash_row(cx, 1);
    click(cx, row.center(), 1);
    assert!(has_details(&pane, cx, ix));

    click(cx, row.center(), 1);
    assert!(!has_details(&pane, cx, ix), "the row's own line folds them");
    assert_eq!(stash_row(cx, 0), row);
    assert_eq!(stash_row(cx, 1), next, "the rows below move back");
}

#[gpui::test]
fn several_rows_stay_open_and_a_click_in_details_selects_their_row_again(
    cx: &mut gpui::TestAppContext,
) {
    let (store, _view, pane, cx) = open_sidebar(cx);
    let first = stash_ix(&pane, cx, 0);
    let at = stash_row(cx, 0).center();
    click(cx, at, 1);
    let at = stash_row(cx, 1).center();
    click(cx, at, 1);
    let second = stash_ix(&pane, cx, 1);
    assert!(
        has_details(&pane, cx, first),
        "opening one keeps the other open"
    );
    assert!(has_details(&pane, cx, second));
    assert!(revealed(&store, &stash_id(1)));

    // Off its buttons, at the left of its first line.
    let details = bounds(cx, format!("sidebar_item_details_{}", first + 1)).unwrap();
    click(
        cx,
        point(details.left() + px(4.0), details.top() + px(6.0)),
        1,
    );
    assert!(
        revealed(&store, &stash_id(0)),
        "a click in the details reveals their row's commit again"
    );
    assert!(has_details(&pane, cx, first), "and folds nothing");
    assert!(has_details(&pane, cx, second));

    cx.simulate_keystrokes("space");
    test_support::redraw(cx);
    assert!(!has_details(&pane, cx, first));
    let second = stash_ix(&pane, cx, 1);
    assert!(has_details(&pane, cx, second));
}

#[gpui::test]
fn a_double_click_runs_the_rows_action_and_leaves_the_row_under_the_pointer(
    cx: &mut gpui::TestAppContext,
) {
    let (store, _view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 1);
    let row = stash_row(cx, 1);
    let at = row.center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    let idle = ops_rev(&store);

    click(cx, at, 1);
    assert_eq!(stash_row(cx, 1), row, "the first click moves nothing");
    click(cx, at, 2);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while ops_rev(&store) == idle {
        assert!(
            std::time::Instant::now() < deadline,
            "the double click applies the stash"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        has_details(&pane, cx, ix),
        "the second click of a double click does not fold"
    );
    assert_eq!(stash_row(cx, 1), row);
    assert!(stash_row(cx, 1).contains(&at), "still under the pointer");
}

struct PaintedSidebar {
    scene: SceneCapture,
    cx: gpui::TestAppContext,
    handle: gpui::WindowHandle<GitCometView>,
    scale: f32,
}

impl PaintedSidebar {
    fn open(
        state: Arc<AppState>,
        configure: impl FnOnce(&mut SidebarPaneView, &mut gpui::Context<SidebarPaneView>),
    ) -> (Self, SidebarPresentation, AppTheme) {
        let scene = SceneCapture::default();
        let mut cx = scene.app_with_assets(crate::assets::GitCometAssets::default());
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        store.replace_snapshot_for_test(state.clone());
        let handle = cx
            .open_headless_window(gpui::size(px(1100.0), px(1100.0)), |window, app| {
                app.new(|cx| GitCometView::new(store, events, None, window, cx))
            })
            .unwrap();
        let (list, theme, scale) = handle
            .update(&mut cx, |view, window, cx| {
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                let list = view.sidebar_pane.update(cx, |pane, cx| {
                    configure(pane, cx);
                    pane.branch_sidebar_presentation_cached().unwrap()
                });
                (list, AppTheme::current(cx), window.scale_factor())
            })
            .unwrap();
        cx.run_until_parked();
        let sidebar = Self {
            scene,
            cx,
            handle,
            scale,
        };
        (sidebar, list, theme)
    }

    /// The test font paints no glyphs, so this checks the SVG's colour
    /// even when the slot also contains a count.
    fn assert_icon(&mut self, selector: String, expected: gpui::Rgba) -> gpui::Point<Pixels> {
        let window = self.handle.into();
        self.cx.capture_screenshot(window).unwrap();
        let slot = self
            .cx
            .update_window(window, |_, window, _| window.debug_bounds(&selector))
            .unwrap()
            .unwrap_or_else(|| panic!("{selector}"));
        let area = slot.scale(self.scale);
        let color = gpui::Hsla::from(expected);
        assert!(
            self.scene
                .monochrome_sprites()
                .iter()
                .any(|icon| icon.color == color && area.contains(&icon.bounds.center())),
            "{selector} {slot:?} missing {expected:?}"
        );
        slot.center()
    }
}

#[test]
fn sidebar_arrows_match_their_ref_icons_when_the_pointer_moves_over_the_row() {
    use crate::view::lane_colors::BranchLaneColors;

    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let selected = "shared/topic-000000";
    let current = "shared/topic-000001";
    repo.head_branch = Loadable::Ready(current.into());
    repo.history_state.selected_commit = Some(CommitId("a".into()));
    let lanes = BranchLaneColors::for_repo(repo);
    let (lane, current_lane) = (lanes.branch(selected), lanes.branch(current));
    let id = repo.id;
    let (mut paint, list, theme) = PaintedSidebar::open(state, |pane, cx| {
        pane.set_selected_branch(id, BranchMenuTarget::local(selected), None, cx);
    });
    let branch = |branch: BranchMenuTarget| {
        list.rows
            .iter()
            .position(
                |row| matches!(row, BranchSidebarRow::Branch { target, .. } if *target == branch),
            )
            .unwrap()
    };
    let tag = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
        .unwrap();
    let colors = theme.colors.sidebar;
    let lane_color = theme.graph_lane_palette.color_at(lane);
    let current_color = theme.graph_lane_palette.color_at(current_lane);
    assert_ne!(current_color, colors.accent);
    for (ix, expected) in [
        (branch(BranchMenuTarget::local(selected)), lane_color),
        (branch(BranchMenuTarget::local(current)), current_color),
        (
            branch(BranchMenuTarget::remote("origin", selected)),
            colors.icon,
        ),
        (tag, colors.icon),
    ] {
        let position = paint.assert_icon(format!("sidebar_item_glyph_{ix}"), expected);
        paint
            .cx
            .update_window(paint.handle.into(), |_, window, app| {
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                    app,
                );
                let _ = window.draw(app);
            })
            .unwrap();
        paint.assert_icon(format!("sidebar_fold_closed_{ix}"), expected);
    }
}

#[test]
fn expanded_worktrees_color_push_and_pull_arrows_by_direction() {
    use gitcomet_core::domain::{BranchPublication, Upstream, UpstreamDivergence};

    let (mut state, _) = two_worktree_state();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    let branches = Arc::make_mut(branches);
    branches[0].name = "main".into();
    branches[0].upstream = Some(Upstream {
        remote: "origin".into(),
        branch: "main".into(),
    });
    branches[0].divergence = Some(UpstreamDivergence {
        ahead: 2,
        behind: 1,
    });
    branches[1].name = "feature".into();
    branches[1].publication = BranchPublication::Unpushed { commits: 3 };

    let main = BranchMenuTarget::local("main");
    let is_main = |row: &BranchSidebarRow| matches!(row, BranchSidebarRow::Branch { target, .. } if target == &main);
    let (mut paint, list, theme) = PaintedSidebar::open(state, |pane, cx| {
        let list = pane.branch_sidebar_presentation_cached().unwrap();
        for (ix, row) in list.rows.iter().enumerate().rev() {
            if matches!(row, BranchSidebarRow::WorktreeItem { .. }) || is_main(row) {
                let toggle = DetailsToggle::for_row(ix, &list.row_keys[ix], row).unwrap();
                pane.click_row_details(&toggle, cx);
            }
        }
    });
    let (current, linked) = worktree_indices(&list);
    let branch = list.rows.iter().position(is_main).unwrap();
    let colors = theme.colors.sidebar;
    for (ix, direction, expected) in [
        (current, "push", colors.success),
        (current, "pull", colors.warning),
        (linked, "push", colors.success),
        (branch, "push", colors.secondary),
        (branch, "pull", colors.secondary),
    ] {
        paint.assert_icon(
            format!("sidebar_details_{direction}_badge_{}", ix + 1),
            expected,
        );
    }
}

#[gpui::test]
fn the_fold_arrow_shows_on_hover_and_points_by_the_rows_state(cx: &mut gpui::TestAppContext) {
    let (_store, _view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 0);
    let row = stash_row(cx, 0);
    let closed = format!("sidebar_fold_closed_{ix}");
    let open = format!("sidebar_fold_open_{ix}");
    assert!(
        bounds(cx, closed.clone()).is_none(),
        "no arrow without the pointer"
    );

    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    let arrow = bounds(cx, closed.clone()).expect("a closed row's arrow points right");
    assert!(arrow.right() <= row.left() + px(40.0), "at the row's left");
    assert!(bounds(cx, open.clone()).is_none());

    click(cx, row.center(), 1);
    assert!(
        bounds(cx, open.clone()).is_some(),
        "an open row's points down"
    );
    assert!(bounds(cx, closed).is_none());

    // Off the row, over its details, the arrow goes.
    let details = bounds(cx, format!("sidebar_item_details_{}", ix + 1)).unwrap();
    cx.simulate_mouse_move(details.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    assert!(bounds(cx, open).is_none());
}

#[gpui::test]
fn an_open_rows_actions_button_stays_shown_without_the_pointer(cx: &mut gpui::TestAppContext) {
    let (_store, view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 0);
    let at = stash_row(cx, 0).center();
    click(cx, at, 1);
    assert!(has_details(&pane, cx, ix));
    let actions = bounds(cx, "stash_age_0_actions".to_owned()).expect("the button's slot");

    // Take the pointer off the row, then press where the button is without
    // moving there first: only a button already shown takes the press.
    let elsewhere = bounds(cx, format!("sidebar_item_details_{}", ix + 1)).unwrap();
    cx.simulate_mouse_move(elsewhere.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    cx.simulate_mouse_down(
        actions.center(),
        MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        actions.center(),
        MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(
        matches!(
            cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
            Some(PopoverKind::StashMenu { stash, .. }) if stash.index == 0
        ),
        "the shown button opens the stash's menu"
    );
    assert!(has_details(&pane, cx, ix), "and the press folds nothing");
}

fn check_expanded_header(
    view: &Entity<GitCometView>,
    ix: usize,
    header: &'static str,
    cx: &mut VisualTestContext,
) -> (gpui::Background, PopoverKind) {
    use crate::test_support::painted_control_quads as paint;

    let details: &'static str = format!("sidebar_item_details_{}", ix + 1).leak();
    let top = cx.debug_bounds(header).unwrap();
    let body = cx.debug_bounds(details).unwrap();
    assert_eq!(top.bottom(), body.top());
    assert_eq!(top.size.width, body.size.width);
    let fill = |cx: &mut VisualTestContext, selector| paint(cx, selector).last().unwrap().0;
    cx.simulate_mouse_move(body.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    let resting = fill(cx, details);
    assert_eq!(fill(cx, header), resting, "{header} at rest");

    cx.simulate_mouse_move(top.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    let hovered = fill(cx, header);
    assert_ne!(hovered, resting, "{header} on hover");
    assert_eq!(fill(cx, details), resting);

    let menu = test_support::right_click_menu(cx, view, header).expect("the row's menu opens");
    let active = cx.update(|_, app| AppTheme::current(app).active_overlay().into());
    assert_eq!(fill(cx, header), active, "{header} with its menu open");
    assert_ne!(active, hovered);
    assert_eq!(fill(cx, details), resting);

    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert_eq!(fill(cx, header), resting, "{header} after closing its menu");
    assert_eq!(fill(cx, details), resting);

    let copy = bounds(cx, format!("sidebar_details_{}_copy", ix + 1));
    let action = bounds(cx, format!("sidebar_details_{}_action_0", ix + 1));
    let padding = gpui::point(body.left() + px(8.0), body.top() + px(6.0));
    for at in std::iter::once(padding).chain(
        [copy, action]
            .into_iter()
            .flatten()
            .map(|button| button.center()),
    ) {
        let modifiers = gpui::Modifiers::default();
        cx.simulate_mouse_move(at, None, modifiers);
        cx.simulate_mouse_down(at, MouseButton::Right, modifiers);
        cx.simulate_mouse_up(at, MouseButton::Right, modifiers);
        cx.run_until_parked();
        test_support::redraw(cx);
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            assert_eq!(
                host.popover_kind_for_tests().as_ref(),
                Some(&menu),
                "{details}"
            );
            assert_eq!(host.popover_point_for_tests(), Some(at));
        });
        assert_eq!(
            fill(cx, details),
            active,
            "{details} with its own menu open"
        );
        assert_eq!(fill(cx, header), resting, "the body invoked the menu");
        cx.simulate_keystrokes("escape");
        test_support::redraw(cx);
        assert_eq!(fill(cx, details), resting);
    }
    (resting, menu)
}

#[gpui::test]
fn expanded_stash_headers_highlight_without_changing_their_details_or_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (store, view, pane, cx) = open_sidebar(cx);
    for index in [1, 0] {
        let row = stash_row(cx, index);
        click(cx, row.center(), 1);
    }
    let mut state = details_fixture();
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(stash_id(0));
    store.replace_snapshot_for_test(state.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        });
    });
    test_support::redraw(cx);
    let theme = cx.update(|_, app| AppTheme::current(app));
    let surface = theme.colors.sidebar.background;
    let selected: gpui::Background = crate::view::selected_row_bg(theme).into();
    for (index, row) in ["stash_sidebar_row_0", "stash_sidebar_row_1"]
        .into_iter()
        .enumerate()
    {
        let ix = stash_ix(&pane, cx, index);
        let (fill, menu) = check_expanded_header(&view, ix, row, cx);
        assert_ne!(fill, surface.into());
        assert_eq!(fill == selected, index == 0);
        assert!(matches!(menu, PopoverKind::StashMenu { stash, .. } if stash.index == index));
    }
}

#[gpui::test]
fn a_branch_in_the_rail_selects_its_tip_without_opening_details(cx: &mut gpui::TestAppContext) {
    let (store, view, pane, cx) = open_sidebar(cx);
    let target = BranchMenuTarget::local("shared/topic-000000");
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(
                CollapsedSidebarSection::Builtin(SidebarSection::Local),
                cx,
            );
        })
    });
    test_support::redraw(cx);
    let ix = branch_ix(&pane, cx, &target);
    let label = bounds(cx, format!("sidebar_branch_label_{ix}")).unwrap();
    click(cx, label.center(), 1);
    cx.update(|_, app| {
        let pane = pane.read(app);
        assert_eq!(pane.selected_branch().unwrap().target, target);
        let repo = &store.snapshot().repos[0];
        assert!(pane.open_details.open_keys(repo).is_empty());
    });
    cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(false, cx)));
    test_support::redraw(cx);
    let ix = branch_ix(&pane, cx, &target);
    assert!(!has_details(&pane, cx, ix));
}

#[gpui::test]
fn a_branch_opens_details_only_at_its_natural_position(cx: &mut gpui::TestAppContext) {
    let mut state = long_list_tests::branch_fixture(120);
    Arc::make_mut(&mut state).repos[0]
        .history_state
        .selected_commit = Some(CommitId("a".into()));
    let repo_id = state.repos[0].id;
    let (store, _view, pane, cx) = open_with_state(cx, state);
    let target = BranchMenuTarget::local("shared/topic-000080");
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.set_selected_branch(repo_id, target.clone(), None, cx)
        })
    });
    test_support::redraw(cx);
    let ix = branch_ix(&pane, cx, &target);
    let stuck = cx.debug_bounds("sidebar_sticky_selected_branch").unwrap();
    let natural_top = cx.update(|_, app| px(pane.read(app).sidebar_row_tops_for_test().top(ix)));
    assert!(natural_top > stuck.bottom());
    click(cx, stuck.center(), 1);
    assert!(revealed(&store, &CommitId("a".into())));
    assert!(!has_details(&pane, cx, ix));

    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.branches_scroll
                .scroll_to_item_strict(ix, gpui::ScrollStrategy::Center);
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let label = bounds(cx, format!("sidebar_branch_label_{ix}")).unwrap();
    assert!(label.bottom() < stuck.top());
    click(cx, label.center(), 1);
    assert!(has_details(&pane, cx, ix));
}

#[gpui::test]
fn open_local_and_remote_branch_headers_highlight_and_keep_their_own_actions_button(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, view, pane, cx) = open_sidebar(cx);
    for target in [
        BranchMenuTarget::local("shared/topic-000000"),
        BranchMenuTarget::remote("origin", "shared/topic-000000"),
    ] {
        let ix = branch_ix(&pane, cx, &target);
        let label = bounds(cx, format!("sidebar_branch_label_{ix}")).unwrap();
        click(cx, label.center(), 1);
        assert!(has_details(&pane, cx, ix));
        let header = format!("branch_row_81_{ix}").leak();
        let (_, menu) = check_expanded_header(&view, ix, header, cx);
        assert!(matches!(menu, PopoverKind::BranchMenu { target: opened, .. } if opened == target));
        let actions = bounds(cx, format!("branch_end_{ix}_actions")).unwrap();
        click(cx, actions.center(), 1);
        assert!(matches!(
            cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
            Some(PopoverKind::BranchMenu { target: opened, .. }) if opened == target
        ));
        assert!(has_details(&pane, cx, ix));
        cx.update(|_, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| host.close_popover(cx));
        });
        test_support::redraw(cx);
    }
}

#[gpui::test]
fn the_details_of_an_item_that_goes_away_are_dropped(cx: &mut gpui::TestAppContext) {
    let (_store, view, pane, cx) = open_sidebar(cx);
    let at = stash_row(cx, 2).center();
    click(cx, at, 1);
    let open = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let pane = pane.read(app);
            pane.open_details.open_keys(pane.active_repo().unwrap())
        })
    };
    assert_eq!(open(cx).len(), 1);

    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    if let Loadable::Ready(stashes) = &mut repo.stashes {
        Arc::make_mut(stashes).truncate(2);
    }
    repo.stashes_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        })
    });
    test_support::redraw(cx);
    assert!(open(cx).is_empty(), "the dropped stash's entry is gone");
    assert!(
        !rows(&pane, cx)
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::ItemDetails { .. }))
    );
}

#[gpui::test]
fn a_details_button_runs_its_menu_entrys_command(cx: &mut gpui::TestAppContext) {
    let (store, _view, pane, cx) = open_sidebar(cx);
    let ix = stash_ix(&pane, cx, 0);
    let at = stash_row(cx, 0).center();
    click(cx, at, 1);
    let idle = ops_rev(&store);

    let apply = bounds(cx, format!("sidebar_details_{}_action_0", ix + 1)).expect("Apply");
    click(cx, apply.center(), 1);
    let copy = bounds(cx, format!("sidebar_details_{}_copy", ix + 1)).expect("copy");
    click(cx, copy.center(), 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while ops_rev(&store) == idle {
        assert!(
            std::time::Instant::now() < deadline,
            "the apply reached the store"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        cx.update(|_, app| pane.update(app, |_, cx| crate::clipboard::read_text(cx))),
        Some(stash_id(0).0.to_string()),
        "the SHA is on the clipboard"
    );
    assert!(
        has_details(&pane, cx, ix),
        "neither button folds the details"
    );
}

/// A row scrolled partly out of sight at the top: opening its details keeps
/// it where it is, not the first row below it.
#[gpui::test]
fn opening_a_row_cut_by_the_top_edge_keeps_that_row_in_place(cx: &mut gpui::TestAppContext) {
    let (_store, view, pane, cx) = open_sidebar(cx);
    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.stashes = Loadable::Ready(Arc::new(
        (0..60)
            .map(|index| StashEntry {
                index,
                id: stash_id(index),
                message: format!("On main: stash {index}").into(),
                created_at: None,
            })
            .collect(),
    ));
    repo.stashes_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        })
    });
    test_support::redraw(cx);
    let ix = stash_ix(&pane, cx, 30);
    // Two pixels of the row above the viewport's top.
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            let top = pane.sidebar_row_tops_for_test().top(ix);
            pane.branches_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-(top + 2.0))));
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let drawn_y = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let pane = pane.read(app);
            let scroll = -f32::from(pane.branches_scroll.0.borrow().base_handle.offset().y);
            pane.sidebar_row_tops_for_test().top(ix) - scroll
        })
    };
    assert_eq!(drawn_y(cx), -2.0);

    let list = rows(&pane, cx);
    let toggle = DetailsToggle::for_row(ix, &list.row_keys[ix], &list.rows[ix]).unwrap();
    cx.update(|_, app| {
        pane.update(app, |pane, cx| {
            pane.click_row_details(&toggle, cx);
        })
    });
    test_support::redraw(cx);
    test_support::redraw(cx);
    assert!(has_details(&pane, cx, ix));
    assert_eq!(drawn_y(cx), -2.0, "the opened row did not move");
}

#[gpui::test]
fn a_worktrees_note_and_tooltip_distinguish_a_live_detached_head_from_an_unknown_one(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::Worktree;

    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.spec.workdir = "/tmp/a-very-long-worktree-folder-name".into();
    repo.head_branch = Loadable::Ready("HEAD".to_owned());
    repo.detached_head_commit = Some(CommitId("fa37531".into()));
    repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
        name: "main".into(),
        target: CommitId("7654321".into()),
        upstream: Some(gitcomet_core::domain::Upstream {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let current = Worktree {
        bare: false,
        path: repo.spec.workdir.clone(),
        head: Some(CommitId("7654321".into())),
        branch: Some("main".to_owned()),
        detached: false,
        last_activity: None,
        missing: false,
    };
    let unknown = Worktree {
        path: "/tmp/unknown".into(),
        branch: None,
        ..current.clone()
    };
    repo.worktrees = Loadable::Ready(Arc::new(vec![current, unknown]));
    let (_store, view, pane, cx) = open_with_state(cx, state);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::set_sidebar_width_for_test(view, px(200.0), cx);
        })
    });
    test_support::redraw(cx);
    let list = rows(&pane, cx);
    let worktree = |active| {
        list.rows
            .iter()
            .position(|row| {
                matches!(row,
                    BranchSidebarRow::WorktreeItem { is_active, .. } if *is_active == active
                )
            })
            .unwrap()
    };
    let current = worktree(true);
    let row = bounds(cx, format!("worktree_row_81_{current}")).unwrap();
    let note = bounds(cx, format!("worktree_state_note_{current}")).unwrap();
    assert!(note.top() >= row.bottom());
    let name = bounds(cx, format!("worktree_path_label_{current}")).unwrap();
    cx.simulate_mouse_move(name.center(), None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    let tooltip = test_support::tooltip_text(cx, &view).unwrap();
    assert!(
        tooltip.contains("current worktree") && tooltip.contains("Detached HEAD"),
        "{tooltip}"
    );
    let unknown = worktree(false);
    assert!(bounds(cx, format!("worktree_state_note_{unknown}")).is_none());
    click(cx, name.center(), 1);
    let opened = rows(&pane, cx);
    let BranchSidebarRow::ItemDetails { lines } = &opened.rows[current + 1] else {
        panic!("no details for the current worktree");
    };
    assert!(
        !lines
            .iter()
            .any(|line| matches!(line, sidebar_details::DetailLine::Upstream(_))),
        "{lines:?}"
    );
    assert!(
        tooltip.contains("fa37531") && !tooltip.contains("7654321"),
        "{tooltip}"
    );
}

#[gpui::test]
fn a_worktree_tooltip_keeps_the_live_branch_and_its_commit_together(cx: &mut gpui::TestAppContext) {
    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.head_branch = Loadable::Ready("shared/topic-000000".into());
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: repo.spec.workdir.clone(),
        head: Some(CommitId("abcdef0".into())),
        branch: Some("main".to_owned()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    let (_store, view, pane, cx) = open_with_state(cx, state);
    let ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
        .unwrap();
    let name = bounds(cx, format!("worktree_path_label_{ix}")).unwrap();
    cx.simulate_mouse_move(name.center(), None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    let tooltip = test_support::tooltip_text(cx, &view).unwrap();
    assert!(
        tooltip.contains("shared/topic-000000") && tooltip.lines().any(|line| line == "a"),
        "{tooltip}"
    );
    assert!(!tooltip.contains("abcdef0"), "{tooltip}");
}

fn current_worktree_state() -> Arc<AppState> {
    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.history_state.selected_commit = Some(CommitId("a".into()));
    repo.worktrees = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Worktree {
        bare: false,
        path: repo.spec.workdir.clone(),
        head: repo.history_state.selected_commit.clone(),
        branch: Some("main".to_owned()),
        detached: false,
        last_activity: None,
        missing: false,
    }]));
    state
}

fn two_worktree_state() -> (Arc<AppState>, PathBuf) {
    let mut state = current_worktree_state();
    let path = PathBuf::from("/tmp/feature");
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let Loadable::Ready(trees) = &mut repo.worktrees else {
        unreachable!()
    };
    let mut linked = trees[0].clone();
    linked.path = path.clone();
    linked.branch = Some("feature".to_owned());
    Arc::make_mut(trees).push(linked);
    (state, path)
}

fn worktree_indices(list: &SidebarPresentation) -> (usize, usize) {
    let index = |active| {
        list.rows.iter().position(|row| {
            matches!(row, BranchSidebarRow::WorktreeItem { is_active, .. } if *is_active == active)
        }).unwrap()
    };
    (index(true), index(false))
}

#[gpui::test]
fn linked_tabs_share_open_rows_and_rebuild_actions_for_the_current_worktree(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::sidebar_details::{DetailAction, DetailLine};

    let (mut state, path) = two_worktree_state();
    let main = &mut Arc::make_mut(&mut state).repos[0];
    main.common_dir = Some(main.spec.workdir.join(".git").into());
    let main_path = main.spec.workdir.clone();
    let mut linked = main.clone();
    linked.id = RepoId(82);
    linked.spec.workdir = path;
    let mut separate = linked.clone();
    separate.id = RepoId(83);
    separate.spec.workdir = "/tmp/separate".into();
    separate.common_dir = Some(separate.spec.workdir.join(".git").into());
    Arc::make_mut(&mut state).repos.extend([linked, separate]);
    let (store, view, pane, cx) = open_with_state(cx, state.clone());
    let mut switch = |cx: &mut VisualTestContext, id| {
        Arc::make_mut(&mut state).active_repo = Some(RepoId(id));
        store.replace_snapshot_for_test(state.clone());
        test_support::redraw_from_store(&view, cx);
    };

    let (current, _) = worktree_indices(&rows(&pane, cx));
    let main_row = bounds(cx, format!("worktree_row_81_{current}")).unwrap();
    click(cx, main_row.center(), 1);
    assert!(has_details(&pane, cx, current));
    let stash = stash_row(cx, 0);
    click(cx, stash.center(), 1);

    switch(cx, 82);
    let list = rows(&pane, cx);
    let (current, other) = worktree_indices(&list);
    assert!(!has_details(&pane, cx, current));
    let BranchSidebarRow::ItemDetails { lines } = &list.rows[other + 1] else {
        panic!("the main worktree should still be expanded in the linked tab");
    };
    assert!(
        lines.contains(&DetailLine::Actions(vec![DetailAction::OpenInNewTab(
            main_path
        )]))
    );
    let stash = stash_ix(&pane, cx, 0);
    assert!(has_details(&pane, cx, stash));
    let main_row = bounds(cx, format!("worktree_row_82_{other}")).unwrap();
    click(cx, main_row.center(), 1);

    switch(cx, 83);
    let stash = stash_ix(&pane, cx, 0);
    assert!(
        !has_details(&pane, cx, stash),
        "a separate clone stays closed"
    );
    switch(cx, 81);
    let (current, _) = worktree_indices(&rows(&pane, cx));
    assert!(
        !has_details(&pane, cx, current),
        "the linked tab folded this row"
    );
    let stash = stash_ix(&pane, cx, 0);
    assert!(has_details(&pane, cx, stash));
}

#[gpui::test]
fn current_worktree_marker_spans_the_header_and_details_without_indenting_the_icon(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, _view, pane, cx) = open_with_state(cx, two_worktree_state().0);
    let (current, linked) = worktree_indices(&rows(&pane, cx));
    let header = bounds(cx, format!("worktree_row_81_{current}")).unwrap();
    let icon = bounds(cx, format!("worktree_icon_{current}")).unwrap();
    assert_eq!(
        icon.left(),
        bounds(cx, format!("worktree_icon_{linked}"))
            .unwrap()
            .left()
    );
    let marker = bounds(cx, format!("worktree_marker_{current}")).unwrap();
    assert_eq!(marker.origin, header.origin);
    assert_eq!(marker.size.height, header.size.height);
    assert!(marker.right() < icon.left());
    assert!(bounds(cx, format!("worktree_marker_{linked}")).is_none());
    click(cx, header.center(), 1);
    let body = bounds(cx, format!("sidebar_item_details_{}", current + 1)).unwrap();
    let extension = bounds(cx, format!("worktree_marker_{}", current + 1)).unwrap();
    assert_eq!(
        bounds(cx, format!("worktree_marker_{current}")),
        Some(marker)
    );
    assert_eq!(extension.top(), marker.bottom());
    assert_eq!(extension.bottom(), body.bottom());
    assert_eq!(extension.left(), marker.left());
    assert_eq!(extension.right(), marker.right());
}

#[gpui::test]
fn a_removing_worktree_replaces_its_icon_and_hover_arrow_until_completion(
    cx: &mut gpui::TestAppContext,
) {
    let (mut state, path) = two_worktree_state();
    let (store, view, pane, cx) = open_with_state(cx, state.clone());
    let list = rows(&pane, cx);
    let (current, linked) = worktree_indices(&list);
    let icon = format!("worktree_icon_{linked}");
    let spinner = format!("worktree_removal_spinner_{linked}");
    let arrow = format!("sidebar_fold_closed_{linked}");
    let glyph = format!("sidebar_item_glyph_{linked}");
    let label = format!("worktree_path_label_{linked}");
    let initial = bounds(cx, icon.clone()).unwrap();
    let name = bounds(cx, label.clone()).unwrap();
    assert!(bounds(cx, glyph.clone()).is_some());
    let set_pending =
        |cx: &mut VisualTestContext, state: &mut Arc<AppState>, pending: Vec<PathBuf>| {
            let state_mut = Arc::make_mut(state);
            state_mut.repos[0].worktrees_in_flight = pending.len() as u32;
            let repo_id = state_mut.repos[0].id;
            state_mut.worktree_removals.records = pending
                .into_iter()
                .zip(1..)
                .map(|(path, id)| gitcomet_state::model::WorktreeRemovalRecord {
                    id,
                    repo_id,
                    path,
                    status: gitcomet_state::model::WorktreeRemovalStatus::Running,
                })
                .collect();
            store.replace_snapshot_for_test(state.clone());
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    test_support::push_test_state(view, state.clone(), cx)
                })
            });
            test_support::redraw(cx);
        };
    set_pending(cx, &mut state, vec![path]);
    let busy = bounds(cx, spinner.clone()).expect("the row shows progress");
    assert_eq!(busy.center(), initial.center());
    assert_eq!(bounds(cx, label).unwrap(), name);
    assert!(bounds(cx, glyph).is_none());
    assert!(bounds(cx, format!("sidebar_item_glyph_{current}")).is_some());
    cx.simulate_mouse_move(initial.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    assert_eq!(bounds(cx, spinner.clone()), Some(busy));
    assert!(bounds(cx, arrow.clone()).is_none());
    set_pending(cx, &mut state, vec![]);
    assert!(bounds(cx, spinner).is_none());
    assert!(bounds(cx, arrow).is_some());
    assert_eq!(bounds(cx, icon), Some(initial));
    assert!(std::rc::Rc::ptr_eq(&list.rows, &rows(&pane, cx).rows));
}

#[gpui::test]
fn worktree_sort_moves_expanded_details_with_their_checkout(cx: &mut gpui::TestAppContext) {
    let (state, _) = two_worktree_state();
    let (_store, view, pane, cx) = open_with_state(cx, state);
    let (current, linked) = worktree_indices(&rows(&pane, cx));
    assert!(current < linked);
    let main = bounds(cx, format!("worktree_row_81_{current}")).unwrap();
    click(cx, main.center(), 1);
    assert!(has_details(&pane, cx, current));

    let sort = cx.debug_bounds("sidebar_worktree_sort").unwrap();
    click(cx, sort.center(), 1);
    for selector in [
        "context_menu_git_order",
        "context_menu_last_activity_newest_first",
        "context_menu_last_activity_oldest_first",
        "context_menu_branch_a_z",
        "context_menu_branch_z_a",
        "context_menu_folder_a_z",
        "context_menu_folder_z_a",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    assert!(
        cx.debug_bounds("context_menu_entry_icon_Git order")
            .is_some()
    );
    assert!(
        cx.debug_bounds("context_menu_entry_icon_Branch — A–Z")
            .is_none()
    );
    let branch = cx.debug_bounds("context_menu_branch_a_z").unwrap();
    click(cx, branch.center(), 1);
    assert_eq!(
        cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
        None
    );
    let (current, linked) = worktree_indices(&rows(&pane, cx));
    assert!(linked < current);
    assert!(has_details(&pane, cx, current));
    assert!(!has_details(&pane, cx, linked));

    click(cx, sort.center(), 1);
    assert!(
        cx.debug_bounds("context_menu_entry_icon_Git order")
            .is_none()
    );
    assert!(
        cx.debug_bounds("context_menu_entry_icon_Branch — A–Z")
            .is_some()
    );
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert_eq!(
        cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
        None
    );
    assert_eq!(worktree_indices(&rows(&pane, cx)), (current, linked));
}

#[gpui::test]
fn worktree_sort_accepts_keyboard_selection_while_folded(cx: &mut gpui::TestAppContext) {
    let (state, _) = two_worktree_state();
    let (_store, view, pane, cx) = open_with_state(cx, state);
    let header = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreesHeader { .. }))
        .unwrap();
    let title = bounds(cx, format!("sidebar_section_title_{header}")).unwrap();
    click(cx, title.center(), 1);
    let sort = cx.debug_bounds("sidebar_worktree_sort").unwrap();
    click(cx, sort.center(), 1);
    cx.simulate_keystrokes("end enter");
    test_support::redraw(cx);
    cx.update(|_, app| {
        assert_eq!(test_support::popover_kind(view.read(app), app), None);
        assert_eq!(
            pane.read(app).sidebar_preferences().worktree_sort,
            branch_sidebar::worktree_sort::WorktreeSort::FolderDescending
        );
    });
    assert!(matches!(
        rows(&pane, cx).rows[header],
        BranchSidebarRow::WorktreesHeader {
            collapsed: true,
            ..
        }
    ));
}

/// The header has no button that adds a worktree: sort ends it, and "⋮"
/// opens the menu that adds one.
#[gpui::test]
fn the_worktrees_menu_button_opens_the_menu_without_folding_the_section(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, view, pane, cx) = open_with_state(cx, current_worktree_state());
    let header = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreesHeader { .. }))
        .unwrap();
    let sort = cx.debug_bounds("sidebar_worktree_sort").unwrap();
    let panel = cx.debug_bounds("sidebar_pane").unwrap();
    assert_eq!(panel.right() - sort.right(), px(6.0));
    let actions = bounds(cx, format!("sidebar_section_{header}_actions")).unwrap();
    assert!(actions.right() < sort.left());
    // The button shows once the pointer is on the header.
    cx.simulate_mouse_move(actions.center(), None, gpui::Modifiers::default());
    test_support::redraw(cx);
    click(cx, actions.center(), 1);
    assert_eq!(
        cx.update(|_, app| test_support::popover_kind(view.read(app), app)),
        Some(PopoverKind::worktree(
            RepoId(81),
            WorktreePopoverKind::SectionMenu
        ))
    );
    assert!(
        rows(&pane, cx)
            .rows
            .iter()
            .any(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
    );
}

#[gpui::test]
fn expanded_worktree_header_responds_to_hover_and_its_menu_independently_of_details(
    cx: &mut gpui::TestAppContext,
) {
    let state = current_worktree_state();
    let path = state.repos[0].spec.workdir.clone();
    let (_store, view, pane, cx) = open_with_state(cx, state);
    let ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
        .unwrap();
    let header = format!("worktree_row_81_{ix}").leak();
    let top = cx.debug_bounds(header).unwrap();
    click(cx, top.center(), 1);
    let (fill, menu) = check_expanded_header(&view, ix, header, cx);
    let theme = cx.update(|_, app| AppTheme::current(app));
    assert_eq!(fill, crate::view::selected_row_bg(theme).into());
    assert_eq!(
        menu,
        PopoverKind::worktree(
            RepoId(81),
            WorktreePopoverKind::Menu {
                path,
                branch: Some("main".to_owned())
            },
        ),
    );
    assert!(has_details(&pane, cx, ix));
}

#[gpui::test]
fn open_worktree_activity_refreshes_in_place_and_only_takes_space_when_known(
    cx: &mut gpui::TestAppContext,
) {
    use std::time::{Duration, UNIX_EPOCH};

    let mut state = current_worktree_state();
    let (store, view, pane, cx) = open_with_state(cx, state.clone());
    let ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
        .unwrap();
    let row = bounds(cx, format!("worktree_row_81_{ix}")).unwrap();
    click(cx, row.center(), 1);
    let activity: &'static str = format!("sidebar_details_{}_activity", ix + 1).leak();
    assert!(cx.debug_bounds(activity).is_none());
    let update = |cx: &mut VisualTestContext, state: &mut Arc<AppState>, at| {
        let repo = &mut Arc::make_mut(state).repos[0];
        let Loadable::Ready(trees) = &mut repo.worktrees else {
            unreachable!()
        };
        Arc::make_mut(trees)[0].last_activity = at;
        repo.worktrees_rev += 1;
        repo.branch_sidebar_rev += 1;
        store.replace_snapshot_for_test(state.clone());
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::push_test_state(view, state.clone(), cx)
            })
        });
        test_support::redraw(cx);
    };
    let read = |cx: &mut VisualTestContext| {
        let mark = cx.debug_bounds(activity).expect("last activity is shown");
        cx.simulate_mouse_move(mark.center(), None, gpui::Modifiers::default());
        test_support::wait_for_native_tooltip(cx);
        let value = test_support::tooltip_text(cx, &view).unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
        test_support::redraw(cx);
        value
    };
    update(
        cx,
        &mut state,
        Some(UNIX_EPOCH + Duration::from_secs(86_400)),
    );
    let opened = rows(&pane, cx);
    let first = read(cx);
    update(
        cx,
        &mut state,
        Some(UNIX_EPOCH + Duration::from_secs(172_800)),
    );
    assert_ne!(first, read(cx));
    assert!(std::rc::Rc::ptr_eq(&opened.rows, &rows(&pane, cx).rows));
    update(cx, &mut state, None);
    assert!(has_details(&pane, cx, ix));
    assert!(cx.debug_bounds(activity).is_none());
}

#[gpui::test]
fn open_worktree_details_show_fresh_counts_without_replacing_the_rows(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{FileStatus, FileStatusKind, Worktree};

    let updated = |count: usize| {
        let mut state = details_fixture();
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
            bare: false,
            path: repo.spec.workdir.clone(),
            head: None,
            branch: Some("main".to_owned()),
            detached: false,
            last_activity: None,
            missing: false,
        }]));
        repo.worktree_status = Loadable::Ready(Arc::new(
            (0..count)
                .map(|i| FileStatus {
                    path: format!("{i}.txt").into(),
                    kind: FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                })
                .collect(),
        ));
        repo.worktree_status_rev = count as u64;
        state
    };
    let (store, view, pane, cx) = open_with_state(cx, updated(2));
    let ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::WorktreeItem { .. }))
        .unwrap();
    let row = bounds(cx, format!("worktree_row_81_{ix}")).unwrap();
    click(cx, row.center(), 1);
    let opened = rows(&pane, cx);
    let check = |cx: &mut VisualTestContext, expected: &str| {
        let counts = bounds(cx, format!("sidebar_details_{}_changes", ix + 1)).unwrap();
        cx.simulate_mouse_move(counts.center(), None, gpui::Modifiers::default());
        test_support::wait_for_native_tooltip(cx);
        assert_eq!(
            test_support::tooltip_text(cx, &view).as_deref(),
            Some(expected)
        );
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
        test_support::redraw(cx);
    };
    check(cx, "2 modified");
    let state = updated(5);
    store.replace_snapshot_for_test(state.clone());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        });
    });
    test_support::redraw(cx);
    check(cx, "5 modified");
    assert!(std::rc::Rc::ptr_eq(&opened.rows, &rows(&pane, cx).rows));
}

pub(super) fn details_with_submodule() -> Arc<AppState> {
    let mut state = details_fixture();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.submodules = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Submodule {
        path: "vendor/lib".into(),
        recorded_head: CommitId("1111111aaaa".into()),
        checked_out_head: Some(CommitId("2222222bbbb".into())),
        status: gitcomet_core::domain::SubmoduleStatus::HeadMismatch,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }]));
    repo.submodules_rev += 1;
    state
}

#[gpui::test]
fn sidebar_selection_tracks_tags_and_submodules_across_expansion(cx: &mut gpui::TestAppContext) {
    use crate::test_support::painted_control_quads as paint;
    let mut state = details_with_submodule();
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let tags = repo.tags.ready().unwrap();
    let mut other = tags[0].clone();
    other.name = "same-commit".into();
    repo.history_state.selected_commit = Some(other.target.clone());
    repo.tags = Loadable::Ready(Arc::new(vec![tags[0].clone(), other]));
    let (_store, _view, pane, cx) = open_with_state(cx, state);
    let selected: gpui::Background =
        cx.update(|_, app| crate::view::selected_row_bg(AppTheme::current(app)).into());
    let selected_at = |cx: &mut VisualTestContext, selector: &'static str| {
        paint(cx, selector)
            .iter()
            .any(|(fill, _)| *fill == selected)
    };
    let list = rows(&pane, cx);
    let tag = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
        .unwrap();
    let module = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }))
        .unwrap();
    let tag_header: &'static str = format!("tag_sidebar_row_{tag}").leak();
    let module_header: &'static str = format!("submodule_row_{module}").leak();
    for (ix, selector) in [(tag, tag_header), (module, module_header)] {
        let header = cx.debug_bounds(selector).unwrap();
        click(cx, header.center(), 1);
        cx.simulate_mouse_move(
            gpui::point(px(1.0), px(1.0)),
            None,
            gpui::Modifiers::default(),
        );
        test_support::redraw(cx);
        let body = format!("sidebar_item_details_{}", ix + 1).leak();
        assert!(selected_at(cx, selector), "{selector} header");
        assert!(selected_at(cx, body), "{selector} details");
        if ix == tag {
            assert!(!selected_at(
                cx,
                format!("tag_sidebar_row_{}", tag + 2).leak()
            ));
        } else {
            assert!(!selected_at(
                cx,
                format!("tag_sidebar_row_{}", tag + 1).leak()
            ));
        }
        click(cx, header.center(), 1);
        assert!(cx.debug_bounds(body).is_none());
        assert!(selected_at(cx, selector), "{selector} after folding");
    }
}

#[gpui::test]
fn sidebar_releases_the_highlight_when_a_tag_moves_or_submodule_disappears(
    cx: &mut gpui::TestAppContext,
) {
    let mut state = details_with_submodule();
    let (store, view, pane, cx) = open_with_state(cx, state.clone());
    for tag in [true, false] {
        let ix = rows(&pane, cx)
            .rows
            .iter()
            .position(|row| match row {
                BranchSidebarRow::TagItem { .. } => tag,
                BranchSidebarRow::SubmoduleItem { .. } => !tag,
                _ => false,
            })
            .unwrap();
        let id = if tag {
            format!("tag_sidebar_row_{ix}")
        } else {
            format!("submodule_row_{ix}")
        };
        let row = bounds(cx, id).unwrap();
        click(cx, row.center(), 1);
        assert!(cx.update(|_, app| pane.read(app).item_selection.is_some()));
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        if tag {
            let Loadable::Ready(tags) = &mut repo.tags else {
                unreachable!()
            };
            Arc::make_mut(tags)[0].target = CommitId("8bb".into());
            repo.tags_rev += 1;
        } else {
            repo.submodules = Loadable::Ready(Arc::new(vec![]));
            repo.submodules_rev += 1;
        }
        repo.branch_sidebar_rev += 1;
        store.replace_snapshot_for_test(state.clone());
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::push_test_state(view, state.clone(), cx)
            })
        });
        test_support::redraw(cx);
        assert!(cx.update(|_, app| pane.read(app).item_selection.is_none()));
    }
}

#[gpui::test]
fn open_tag_and_submodule_headers_highlight_independently_of_their_details(
    cx: &mut gpui::TestAppContext,
) {
    let (_store, view, pane, cx) = open_with_state(cx, details_with_submodule());
    let list = rows(&pane, cx);
    let tag = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
        .unwrap();
    let module = list
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }))
        .unwrap();
    for (ix, selector) in [
        (tag, format!("tag_sidebar_row_{tag}")),
        (module, format!("submodule_row_{module}")),
    ] {
        let header = selector.leak();
        let top = cx.debug_bounds(header).unwrap();
        click(cx, top.center(), 1);
        check_expanded_header(&view, ix, header, cx);
        assert!(has_details(&pane, cx, ix));
    }
}

#[gpui::test]
fn a_submodules_detached_state_and_actions_fit_at_minimum_width(cx: &mut gpui::TestAppContext) {
    // Real glyph widths: the test shaper gives every glyph one width.
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (_store, view, pane, cx) = open_with_state(cx, details_with_submodule());
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::set_sidebar_width_for_test(view, px(200.0), cx);
        })
    });
    test_support::redraw(cx);
    let ix = rows(&pane, cx)
        .rows
        .iter()
        .position(|row| matches!(row, BranchSidebarRow::SubmoduleItem { .. }))
        .expect("the submodule is listed");
    let row = bounds(cx, format!("submodule_row_{ix}")).expect("the submodule row");
    click(cx, row.center(), 1);
    assert!(has_details(&pane, cx, ix));
    let details = bounds(cx, format!("sidebar_item_details_{}", ix + 1)).unwrap();
    assert!(details.size.width <= px(202.0), "{details:?}");
    let checked_out = bounds(cx, format!("sidebar_details_{}_line_2", ix + 1)).unwrap();
    let sha = bounds(cx, format!("sidebar_details_{}_checked_out_sha", ix + 1)).unwrap();
    assert!(
        sha.right() <= checked_out.right(),
        "{sha:?} exceeds {checked_out:?}"
    );
    let buttons = format!("sidebar_details_{}_line_3", ix + 1);
    let line = bounds(cx, buttons).expect("the action line");
    for n in 0..2 {
        let button = bounds(cx, format!("sidebar_details_{}_action_{n}", ix + 1))
            .expect("both buttons are drawn");
        assert!(
            button.right() <= line.right() && button.left() >= line.left(),
            "button {n} {button:?} runs past its line {line:?}"
        );
    }
}

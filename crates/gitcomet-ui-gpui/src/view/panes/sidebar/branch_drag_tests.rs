use super::explorer_drag_tests::drag_frame;
use super::*;
use crate::view::test_support::{self, TestBackend};
use gitcomet_core::domain::{Branch, RemoteBranch, Upstream};

const REPO: RepoId = RepoId(81);

/// `main`, checked out, `feature`, `other` and origin's `main` and `other`.
fn fixture(extra: usize) -> Arc<AppState> {
    let mut state = long_list_tests::branch_fixture(extra);
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    let local = |name: &str| Branch {
        name: name.into(),
        target: CommitId("a".into()),
        upstream: (name != "feature").then(|| Upstream {
            remote: "origin".into(),
            branch: name.into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches).extend(["main", "feature", "other"].map(local));
    let remote = |name: &str| RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: CommitId("b".into()),
    };
    repo.remote_branches = Loadable::Ready(Arc::new(["main", "other"].map(remote).to_vec()));
    state
}

struct Sidebar {
    view: gpui::Entity<GitCometView>,
    pane: gpui::Entity<SidebarPaneView>,
    state: Arc<AppState>,
}

impl Sidebar {
    fn open(
        cx: &mut gpui::TestAppContext,
        state: Arc<AppState>,
    ) -> (Self, &mut gpui::VisualTestContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let sidebar = Self { view, pane, state };
        sidebar.push(cx, |_| {});
        cx.update(|_, app| {
            sidebar
                .view
                .update(app, |view, cx| view.set_sidebar_collapsed(false, cx))
        });
        cx.simulate_resize(gpui::size(px(1100.0), px(1100.0)));
        test_support::redraw(cx);
        (sidebar, cx)
    }

    /// What a refresh of the repository brings.
    fn push(&self, cx: &mut gpui::VisualTestContext, change: impl FnOnce(&mut AppState)) {
        let mut state = (*self.state).clone();
        change(&mut state);
        let state = Arc::new(state);
        cx.update(|_, app| {
            self.view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(Arc::clone(&state));
                test_support::push_test_state(view, state, cx);
            })
        });
        test_support::redraw(cx);
    }

    fn row(
        &self,
        cx: &mut gpui::VisualTestContext,
        branch: &BranchMenuTarget,
    ) -> gpui::Bounds<Pixels> {
        self.rows(cx, branch).pop().expect("a row for the branch")
    }

    /// Every painted row of the branch, the pinned one first.
    fn rows(
        &self,
        cx: &mut gpui::VisualTestContext,
        branch: &BranchMenuTarget,
    ) -> Vec<gpui::Bounds<Pixels>> {
        let rows = cx.update(|_, app| {
            self.pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached().unwrap().rows
            })
        });
        let of_branch = |row: &BranchSidebarRow| matches!(row, BranchSidebarRow::Branch { target, .. } if target == branch);
        let painted = |ix: usize| {
            ["pinned_branch_row", "branch_row"]
                .into_iter()
                .find_map(|kind| cx.debug_bounds(format!("{kind}_{}_{ix}", REPO.0).leak()))
        };
        (0..rows.len())
            .filter(|ix| of_branch(&rows[*ix]))
            .filter_map(painted)
            .collect()
    }

    fn popover(&self, cx: &mut gpui::VisualTestContext) -> Option<PopoverKind> {
        cx.update(|_, app| test_support::popover_kind(self.view.read(app), app))
    }

    /// The rows drawn as the place to drop on.
    fn outlined(&self, cx: &mut gpui::VisualTestContext) -> Vec<gpui::Bounds<Pixels>> {
        cx.update(|window, app| {
            let theme = AppTheme::current(app);
            let fill = composite_over(theme.colors.sidebar.background, drag::drop_fill(theme));
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| quad.background == fill.into())
                .map(|quad| quad.bounds.map(|value| px(value.0 / scale)))
                .collect()
        })
    }
}

fn local(name: &'static str) -> BranchMenuTarget {
    BranchMenuTarget::local(name)
}

fn remote(name: &'static str) -> BranchMenuTarget {
    BranchMenuTarget::remote("origin", name)
}

fn drag_to(cx: &mut gpui::VisualTestContext, to: Point<Pixels>) {
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Default::default());
    test_support::redraw(cx);
}

fn drag_from(cx: &mut gpui::VisualTestContext, from: Point<Pixels>) {
    cx.simulate_mouse_move(from, None, Default::default());
    cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
    drag_to(cx, from + gpui::point(px(6.0), px(0.0)));
    assert!(cx.update(|_, app| app.has_active_drag()));
}

fn release(cx: &mut gpui::VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    test_support::redraw(cx);
}

fn drop_menu(source: BranchMenuTarget, target: BranchMenuTarget) -> Option<PopoverKind> {
    Some(PopoverKind::BranchDropMenu(BranchDrop {
        repo_id: REPO,
        source,
        target,
    }))
}

#[gpui::test]
fn dropping_a_branch_on_another_opens_the_menu_there_and_runs_nothing(
    cx: &mut gpui::TestAppContext,
) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    let (feature, main) = (local("feature"), local("main"));
    let start = sidebar.row(cx, &feature).center();
    let over = sidebar.row(cx, &main);
    let marked = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = sidebar.pane.read(app);
            pane.active_context_menu_invoker.clone()
        })
    };
    cx.simulate_mouse_down(over.center(), MouseButton::Right, Default::default());
    cx.simulate_mouse_up(over.center(), MouseButton::Right, Default::default());
    test_support::redraw(cx);
    let own_menu = marked(cx);
    assert!(own_menu.is_some());
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert_eq!(marked(cx), None);

    drag_from(cx, start);
    assert!(sidebar.outlined(cx).is_empty(), "not on itself");
    assert!(cx.debug_bounds("branch_drag_preview").is_some());
    drag_to(cx, over.center());
    assert_eq!(sidebar.outlined(cx), [over]);
    release(cx, over.center());

    assert_eq!(sidebar.popover(cx), drop_menu(feature, main));
    assert_eq!(marked(cx), own_menu, "the row shows whose menu is open");
    assert!(sidebar.outlined(cx).is_empty());
    assert!(cx.debug_bounds("branch_drag_preview").is_none());
    let menu = cx.debug_bounds("context_menu_merge").unwrap();
    assert!((menu.left() - over.center().x).abs() < px(40.0), "{menu:?}");
    let ran = cx.update(|_, app| {
        let state = sidebar.view.read(app).store.snapshot();
        state.repos[0].local_actions_in_flight
    });
    assert_eq!(ran, 0);
}

#[gpui::test]
fn a_pair_with_nothing_to_offer_takes_no_drop(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    for (source, target) in [
        (remote("main"), remote("other")),
        (local("main"), local("main")),
    ] {
        let start = sidebar.row(cx, &source).center();
        let end = sidebar.row(cx, &target).center() + gpui::point(px(20.0), px(0.0));
        drag_from(cx, start);
        drag_to(cx, end);
        assert!(sidebar.outlined(cx).is_empty(), "{source:?} on {target:?}");
        release(cx, end);
        assert_eq!(sidebar.popover(cx), None, "{source:?} on {target:?}");
    }
}

#[gpui::test]
fn a_pinned_branch_can_be_dragged_and_dropped_on(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    let (feature, main) = (local("feature"), local("main"));
    let key = feature.key();
    cx.update(|_, app| {
        sidebar.pane.update(app, |pane, cx| {
            let workdir = sidebar.state.repos[0].spec.workdir.clone();
            pane.sidebar_pinned_branches_by_repo
                .insert(workdir, BTreeSet::from([key.to_string()]));
            pane.sidebar_presentation_cache = SidebarPresentationCache::default();
            cx.notify();
        })
    });
    test_support::redraw(cx);
    let pinned = sidebar.rows(cx, &feature);
    assert_eq!(pinned.len(), 2, "the pin and the row in the tree");
    let pin = pinned[0].center();
    let over = sidebar.row(cx, &main).center();
    for (from, to, source, target) in [(pin, over, &feature, &main), (over, pin, &main, &feature)] {
        drag_from(cx, from);
        drag_to(cx, to);
        release(cx, to);
        assert_eq!(
            sidebar.popover(cx),
            drop_menu(source.clone(), target.clone())
        );
        cx.simulate_keystrokes("escape");
        test_support::redraw(cx);
        assert_eq!(sidebar.popover(cx), None);
    }
}

#[gpui::test]
fn the_list_scrolls_while_a_branch_is_held_at_its_edge(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(400));
    let dragged = local("shared/topic-000001");
    let start = sidebar.row(cx, &dragged).center();
    let scroll = cx.update(|_, app| sidebar.pane.read(app).list_scroll_for_test());
    let bounds = scroll.bounds();
    let hidden = local("shared/topic-000300");
    drag_from(cx, start);
    let edge = gpui::point(start.x, bounds.bottom() - px(8.0));
    drag_to(cx, edge);
    let mut last = scroll.offset().y;
    for frame in 0..6 {
        drag_frame(cx, std::time::Duration::from_millis(16));
        let now = scroll.offset().y;
        assert!(now < last - px(1.0), "frame {frame}: {now:?}");
        last = now;
    }
    // Away from the edge the list rests.
    drag_to(cx, bounds.center());
    let rest = scroll.offset().y;
    drag_frame(cx, std::time::Duration::from_millis(64));
    assert_eq!(scroll.offset().y, rest);

    // A row that was out of view at the start takes the drop.
    cx.update(|_, app| {
        sidebar.pane.update(app, |pane, cx| {
            let rows = pane.branch_sidebar_presentation_cached().unwrap().rows;
            let ix = rows
                .iter()
                .position(|row| matches!(row, BranchSidebarRow::Branch { target, .. } if *target == hidden))
                .unwrap();
            pane.branches_scroll
                .scroll_to_item(ix, gpui::ScrollStrategy::Center);
            cx.notify();
        })
    });
    test_support::redraw(cx);
    test_support::redraw(cx);
    let over = sidebar.row(cx, &hidden).center();
    drag_to(cx, over);
    release(cx, over);
    assert_eq!(sidebar.popover(cx), drop_menu(dragged, hidden));
}

#[gpui::test]
fn escape_at_the_edge_stops_the_list_and_the_highlight(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(400));
    // The headers of later sections would cover the rows at the edge.
    let later = SidebarSection::DEFAULT_ORDER
        .into_iter()
        .filter(|section| *section != SidebarSection::Local)
        .map(|section| section.storage_key().to_owned())
        .collect();
    cx.update(|_, app| {
        sidebar.pane.update(app, |pane, cx| {
            pane.set_sidebar_preferences(SidebarPreferences::hiding(later), cx)
        })
    });
    test_support::redraw(cx);
    let start = sidebar.row(cx, &local("shared/topic-000001")).center();
    let scroll = cx.update(|_, app| sidebar.pane.read(app).list_scroll_for_test());
    let edge = gpui::point(start.x, scroll.bounds().bottom() - px(8.0));
    let frame = std::time::Duration::from_millis(16);
    drag_from(cx, start);
    drag_to(cx, edge);
    let before = scroll.offset().y;
    drag_frame(cx, frame);
    assert!(scroll.offset().y < before);
    assert_eq!(sidebar.outlined(cx).len(), 1);

    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    let rest = scroll.offset().y;
    for _ in 0..3 {
        drag_frame(cx, frame);
    }
    assert_eq!(scroll.offset().y, rest);
    assert!(sidebar.outlined(cx).is_empty());
    assert!(cx.debug_bounds("branch_drag_preview").is_none());
    release(cx, edge);
    assert_eq!(sidebar.popover(cx), None);
}

#[gpui::test]
fn escape_ends_the_drag_and_leaves_the_search_open(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    cx.update(|window, app| {
        sidebar
            .pane
            .update(app, |pane, cx| pane.open_search(window, cx))
    });
    test_support::redraw(cx);
    let start = sidebar.row(cx, &local("feature")).center();
    let over = sidebar.row(cx, &local("main")).center();
    drag_from(cx, start);
    drag_to(cx, over);

    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);

    assert!(!cx.update(|_, app| app.has_active_drag()));
    assert!(cx.update(|_, app| sidebar.pane.read(app).branch_search_open));
    release(cx, over);
    assert_eq!(sidebar.popover(cx), None);
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert!(!cx.update(|_, app| sidebar.pane.read(app).branch_search_open));
}

#[gpui::test]
fn escape_ends_a_drag_in_the_rails_popover_and_leaves_it_open(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    let section = CollapsedSidebarSection::Builtin(SidebarSection::Local);
    cx.update(|_, app| {
        sidebar.view.update(app, |view, cx| {
            view.set_sidebar_collapsed(true, cx);
            view.open_sidebar_collapsed_popover(section.clone(), cx);
        })
    });
    for _ in 0..25 {
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, app| window.simulate_next_frame(app));
        test_support::redraw(cx);
    }
    let start = sidebar.row(cx, &local("feature")).center();
    let over = sidebar.row(cx, &local("main")).center();
    drag_from(cx, start);
    cx.simulate_keystrokes("escape");
    test_support::redraw(cx);
    assert!(!cx.update(|_, app| app.has_active_drag()));
    assert_eq!(
        cx.update(|_, app| sidebar.pane.read(app).collapsed_popover_section.clone()),
        Some(section)
    );
    release(cx, start);

    drag_from(cx, start);
    drag_to(cx, over);
    release(cx, over);
    assert_eq!(
        sidebar.popover(cx),
        drop_menu(local("feature"), local("main"))
    );
}

#[gpui::test]
fn a_branch_that_is_gone_when_it_is_dropped_offers_nothing(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    let start = sidebar.row(cx, &local("feature")).center();
    drag_from(cx, start);
    sidebar.push(cx, |state| {
        let repo = &mut state.repos[0];
        let Loadable::Ready(branches) = &mut repo.branches else {
            unreachable!()
        };
        Arc::make_mut(branches).retain(|branch| branch.name != "feature");
        repo.branches_rev += 1;
        repo.branch_sidebar_rev += 1;
    });
    let over = sidebar.row(cx, &local("main")).center();
    drag_to(cx, over);
    assert!(sidebar.outlined(cx).is_empty());
    release(cx, over);
    assert_eq!(sidebar.popover(cx), None);
}

/// Ids of repositories are only unique within a window.
#[gpui::test]
fn a_branch_from_another_repository_or_window_is_refused(cx: &mut gpui::TestAppContext) {
    let (sidebar, cx) = Sidebar::open(cx, fixture(0));
    cx.update(|_, app| {
        let here = sidebar.pane.entity_id();
        let elsewhere = sidebar.view.entity_id();
        let pane = sidebar.pane.read(app);
        let accepts = |repo_id, sidebar| {
            let drag = branch_drag::BranchDrag {
                repo_id,
                sidebar,
                branch: local("feature"),
            };
            pane.branch_drop(here, &drag, &local("main")).is_some()
        };
        assert!(accepts(REPO, here));
        assert!(!accepts(RepoId(82), here));
        assert!(!accepts(REPO, elsewhere));
    });
}

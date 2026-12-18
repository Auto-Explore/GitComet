use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::test_support::{push_test_state, redraw};

const REPO: RepoId = RepoId(22);
const TARGET: &str = "0123456789abcdef";

fn open_reflog(
    cx: &mut gpui::TestAppContext,
    at: Point<Pixels>,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            let repo = opening_repo_state(REPO, Path::new("/test/Comet"));
            push_test_state(view, app_state_with_repo(repo, REPO), cx);
            view.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::ReflogEntryMenu {
                        repo_id: REPO,
                        selector: "HEAD@{2}".into(),
                        target: CommitId(TARGET.into()),
                    },
                    at,
                    window,
                    cx,
                );
            });
        });
    });
    redraw(cx);
    (view, cx)
}

fn popover(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> Option<PopoverKind> {
    cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    })
}

fn key(cx: &mut gpui::VisualTestContext, key: &str) {
    simulate_key_press(cx, key);
    redraw(cx);
}

#[gpui::test]
fn short_menus_and_submenus_share_the_scaled_minimum_and_fit_narrow_windows(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    for (percent, window_width, expected) in
        [(100, 1100., 280.), (150, 1280., 420.), (150, 320., 272.)]
    {
        crate::view::panels::tests::set_ui_scale_percent_for_test(cx, &view, percent);
        cx.simulate_resize(size(px(window_width), px(900.)));
        redraw(cx);
        key(cx, "right");
        for (panel, entry) in [
            ("app_popover", "context_menu_reset"),
            ("context_submenu_1", "context_menu_reset_soft"),
        ] {
            let menu = cx.debug_bounds(panel).unwrap();
            let row = cx.debug_bounds(entry).unwrap();
            assert!(
                menu.size.width >= px(expected - 1.),
                "{percent}% {panel}: {menu:?}"
            );
            let margin = px(16. * percent as f32 / 100.);
            assert!(
                menu.left() >= margin && menu.right() <= px(window_width) - margin,
                "{panel}: {menu:?}"
            );
            assert!(
                row.size.width >= menu.size.width - px(22.),
                "{panel}: {row:?} {menu:?}"
            );
        }
        key(cx, "left");
    }
}

#[gpui::test]
fn reset_keyboard_navigation_returns_one_level_then_opens_the_exact_prompt(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    assert!(cx.debug_bounds("context_menu_reset").is_some());
    assert!(cx.debug_bounds("context_menu_reset_soft").is_none());
    for (open, close) in [("right", "left"), ("enter", "escape"), ("space", "left")] {
        key(cx, open);
        let parent = cx.debug_bounds("context_menu_reset").unwrap();
        let child = cx.debug_bounds("context_menu_reset_soft").unwrap();
        assert!(child.left() >= parent.right(), "{parent:?} {child:?}");
        assert!(
            (child.top() - parent.top()).abs() <= px(2.),
            "{parent:?} {child:?}"
        );
        key(cx, close);
        assert!(cx.debug_bounds("context_menu_reset_soft").is_none());
        assert!(matches!(
            popover(&view, cx),
            Some(PopoverKind::ReflogEntryMenu { .. })
        ));
    }
    key(cx, "right");
    key(cx, "end");
    key(cx, "up");
    key(cx, "enter");
    assert_eq!(
        popover(&view, cx),
        Some(PopoverKind::ResetPrompt {
            repo_id: REPO,
            target: TARGET.to_owned(),
            mode: ResetMode::Mixed,
        })
    );
}

#[gpui::test]
fn hovering_opens_reset_after_a_delay_and_clicking_hard_still_prompts(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(980.), px(680.)));
    cx.simulate_resize(size(px(1060.), px(730.)));
    redraw(cx);
    let parent = cx.debug_bounds("context_menu_reset").unwrap();
    cx.simulate_mouse_move(parent.center(), None, gpui::Modifiers::default());
    cx.run_until_parked();
    redraw(cx);
    assert!(cx.debug_bounds("context_menu_reset_hard").is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    redraw(cx);
    let hard = cx.debug_bounds("context_menu_reset_hard").unwrap();
    for selector in [
        "context_menu_entry_icon_Reset",
        "context_menu_entry_icon_Reset soft",
        "context_menu_entry_icon_Reset mixed",
        "context_menu_entry_icon_Reset hard",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    let viewport = cx.update(|window, _| window.viewport_size());
    assert!(hard.left() >= px(0.) && hard.bottom() <= viewport.height);
    assert!(hard.right() <= parent.left(), "{parent:?} {hard:?}");
    cx.simulate_mouse_move(hard.center(), None, gpui::Modifiers::default());
    cx.simulate_click(hard.center(), gpui::Modifiers::default());
    redraw(cx);
    assert_eq!(
        popover(&view, cx),
        Some(PopoverKind::ResetPrompt {
            repo_id: REPO,
            target: TARGET.to_owned(),
            mode: ResetMode::Hard,
        })
    );
}

#[gpui::test]
fn reset_click_opens_immediately_and_escape_restores_the_invoking_menu(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    let position = cx.debug_bounds("context_menu_reset").unwrap().center();
    cx.simulate_click(position, gpui::Modifiers::default());
    redraw(cx);
    assert!(cx.debug_bounds("context_menu_reset_soft").is_some());
    key(cx, "escape");
    assert!(cx.debug_bounds("context_menu_reset_soft").is_none());
    assert!(cx.debug_bounds("context_menu_reset").is_some());
    key(cx, "escape");
    assert!(popover(&view, cx).is_none());
}

#[gpui::test]
fn narrow_windows_provide_a_back_row_and_keep_the_submenu_inside_the_viewport(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    cx.simulate_resize(size(px(380.), px(240.)));
    redraw(cx);
    key(cx, "right");
    let child = cx.debug_bounds("context_submenu_1").unwrap();
    assert!(
        child.left() >= px(16.) && child.right() <= px(364.),
        "{child:?}"
    );
    assert!(
        child.top() >= px(16.) && child.bottom() <= px(224.),
        "{child:?}"
    );
    let back = cx.debug_bounds("context_submenu_back").unwrap();
    cx.simulate_mouse_move(back.center(), None, gpui::Modifiers::default());
    cx.simulate_click(back.center(), gpui::Modifiers::default());
    redraw(cx);
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(350));
    cx.run_until_parked();
    redraw(cx);
    assert!(cx.debug_bounds("context_submenu_1").is_none());
    assert!(matches!(
        popover(&view, cx),
        Some(PopoverKind::ReflogEntryMenu { .. })
    ));
}

#[gpui::test]
fn leaving_a_row_or_dismissing_the_menu_cancels_the_hover_timer(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    let position = cx.debug_bounds("context_menu_reset").unwrap().center();
    let advance = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(350));
        cx.run_until_parked();
        redraw(cx);
    };
    cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
    cx.simulate_mouse_move(point(px(4.), px(4.)), None, gpui::Modifiers::default());
    advance(cx);
    assert!(cx.debug_bounds("context_submenu_1").is_none());
    cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
    key(cx, "escape");
    advance(cx);
    assert!(popover(&view, cx).is_none());
    assert!(cx.debug_bounds("context_submenu_1").is_none());
}

#[gpui::test]
fn the_active_descendant_tracks_the_keyboard_as_it_enters_and_leaves_reset(
    cx: &mut gpui::TestAppContext,
) {
    let (_view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    cx.update(|window, _| window.set_a11y_forced(true));
    redraw(cx);
    let focus = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, _| {
            let tree = window.a11y_tree().unwrap();
            let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            (
                node.role(),
                node.label().map(str::to_owned),
                node.is_expanded(),
            )
        })
    };
    assert_eq!(
        focus(cx),
        (gpui::Role::MenuItem, Some("Reset".into()), Some(false))
    );
    key(cx, "right");
    assert_eq!(
        focus(cx),
        (gpui::Role::MenuItem, Some("Reset soft".into()), None)
    );
    key(cx, "down");
    assert_eq!(
        focus(cx),
        (gpui::Role::MenuItem, Some("Reset mixed".into()), None)
    );
    key(cx, "left");
    assert_eq!(
        focus(cx),
        (gpui::Role::MenuItem, Some("Reset".into()), Some(false))
    );
}

#[gpui::test]
fn hovering_disabled_hard_reset_does_not_redirect_enter_to_soft_reset(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_reflog(cx, point(px(48.), px(72.)));
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let mut repo = opening_repo_state(REPO, Path::new("/test/Comet"));
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
            push_test_state(view, app_state_with_repo(repo, REPO), cx);
        });
    });
    redraw(cx);
    key(cx, "right");
    let hard = cx.debug_bounds("context_menu_reset_hard").unwrap();
    cx.simulate_mouse_move(hard.center(), None, gpui::Modifiers::default());
    key(cx, "enter");
    assert!(matches!(
        popover(&view, cx),
        Some(PopoverKind::ReflogEntryMenu { .. })
    ));
    assert!(cx.debug_bounds("context_menu_reset_hard").is_some());
}

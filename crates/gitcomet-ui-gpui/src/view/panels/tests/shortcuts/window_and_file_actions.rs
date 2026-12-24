use super::*;

#[gpui::test]
fn bottom_status_bar_zoom_button_zooms_this_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(709);
    let commit_id = CommitId("9988776655443322".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bottom_status_zoom_button",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    // At the default scale the button is just its icon.
    assert!(cx.debug_bounds("bottom_status_bar_zoom_icon").is_some());
    let default_button_width = debug_width(cx, "bottom_status_bar_zoom");
    assert!(
        default_button_width < 40.0,
        "expected an icon-only zoom button at the default scale (width={default_button_width})"
    );

    let open_zoom_menu = |cx: &mut gpui::VisualTestContext| {
        let bounds = cx
            .debug_bounds("bottom_status_bar_zoom")
            .expect("zoom button bounds");
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
        assert!(popover_is_open(cx, &view), "expected the zoom menu to open");
    };
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector} to be rendered"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
    };

    open_zoom_menu(cx);
    assert_context_menu_entry_fills_popover_width(cx, "context_menu_125");
    click(cx, "context_menu_125");

    let (percent, own_zoom, default) = cx.update(|window, app| {
        (
            view.read(app).ui_scale_percent,
            crate::ui_scale::window_override(app, window.window_handle().window_id()),
            crate::ui_scale::default_percent(app),
        )
    });
    assert_eq!(percent, 125, "the window takes the chosen zoom");
    assert_eq!(own_zoom, Some(125), "as its own zoom");
    assert_eq!(default, 100, "the default UI scale is untouched");
    assert!(
        !popover_is_open(cx, &view),
        "the menu closes after a choice"
    );
    let zoomed_button_width = debug_width(cx, "bottom_status_bar_zoom");
    assert!(
        zoomed_button_width > default_button_width + 10.0,
        "a zoomed window shows its percent (default={default_button_width}, zoomed={zoomed_button_width})"
    );

    open_zoom_menu(cx);
    click(cx, "context_menu_use_default_100");
    let (percent, own_zoom) = cx.update(|window, app| {
        (
            view.read(app).ui_scale_percent,
            crate::ui_scale::window_override(app, window.window_handle().window_id()),
        )
    });
    assert_eq!((percent, own_zoom), (100, None), "back on the default");
}

/// The cached footer shows whether its window has its own zoom, which can
/// change while the percent does not.
#[gpui::test]
fn clearing_a_zoom_equal_to_the_default_rerenders_the_cached_footer(cx: &mut gpui::TestAppContext) {
    let _cache_guard = crate::view::enable_stable_cached_views_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(711);
    let commit_id = CommitId("1199228833774466".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_cached_footer_zoom",
        std::process::id()
    ));
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(shortcut_fixture_repo(repo_id, &workdir, &commit_id)),
    );
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    let renders = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| view.read(app).bottom_status_bar.read(app).render_count)
    };
    let set_zoom = |cx: &mut gpui::VisualTestContext, percent: Option<u32>| {
        gpui::TestAppContext::update(cx, |app| {
            crate::app::set_window_ui_scale_percent(app, window_id, percent);
        });
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };

    set_zoom(cx, Some(125));
    // The default catches up with the window's zoom; the window keeps its own.
    gpui::TestAppContext::update(cx, |app| {
        crate::ui_scale::set_default(app, 125);
        crate::app::apply_ui_scale_to_windows(app);
    });
    let before = renders(cx);
    set_zoom(cx, None);
    assert!(
        renders(cx) > before,
        "the footer must drop its percent label ({before} renders before)"
    );
    gpui::TestAppContext::update(cx, |app| {
        crate::ui_scale::set_default(app, crate::ui_scale::DEFAULT_UI_SCALE_PERCENT);
    });
}

#[gpui::test]
fn ui_scale_commands_zoom_the_window_that_runs_them(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        let _ = window.draw(app);
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.execute_command("increase-ui-scale", Some(window), cx);
        });
    });
    cx.run_until_parked();

    let own_zoom = cx.update(|window, app| {
        crate::ui_scale::window_override(app, window.window_handle().window_id())
    });
    assert_eq!(own_zoom, Some(110));
    cx.update(|window, app| {
        crate::ui_scale::set_window_percent(app, window.window_handle().window_id(), None);
    });
}

/// The bottom bar only exists in full chrome, so every branding test needs an
/// active repository before the bar is drawn at all.
fn open_repo_for_bottom_status_bar_test(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: RepoId,
    workdir_suffix: &str,
) {
    let commit_id = CommitId("1122334455667788".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_{workdir_suffix}",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn bottom_status_bar_free_label_shares_the_pro_link_and_opens_editions_on_click(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(710), "bottom_status_free_badge");

    let badge_bounds = cx
        .debug_bounds("bottom_status_bar_free_badge")
        .expect("expected bottom status bar free badge bounds");
    let link_bounds = cx.debug_bounds("bottom_status_bar_pro_link").unwrap();
    let badge_center = badge_bounds.center();
    assert!(link_bounds.contains(&badge_center));
    // The label is boxed like the wordmark, so both snap to one text row.
    let wordmark = cx.debug_bounds("bottom_status_bar_brand").unwrap();
    assert_eq!(
        (badge_bounds.top(), badge_bounds.size.height),
        (wordmark.top(), wordmark.size.height)
    );
    let discord = cx.debug_bounds("bottom_status_bar_discord").unwrap();
    let logo = cx.debug_bounds("bottom_status_bar_brand_mark").unwrap();
    assert!(discord.right() <= link_bounds.left() && link_bounds.right() <= logo.left());

    cx.simulate_mouse_move(badge_center, None, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("tooltip_bubble").is_none());
    crate::view::test_support::wait_for_native_tooltip(cx);
    let bubble = cx.debug_bounds("tooltip_bubble").unwrap();
    assert_eq!(bubble.right(), link_bounds.right());
    assert!(bubble.bottom() < link_bounds.top());
    assert_eq!(cx.opened_url(), None);
    assert!(!popover_is_open(cx, &view));

    cx.simulate_click(badge_center, Modifiers::default());
    draw_and_drain_test_window(cx);

    assert!(cx.debug_bounds("tooltip_bubble").is_none());
    assert_eq!(
        cx.opened_url(),
        Some(crate::view::editions_url().unwrap().to_string())
    );
    assert!(
        !popover_is_open(cx, &view),
        "expected the free badge click to leave popovers closed"
    );
}

#[gpui::test]
fn bottom_status_bar_pro_link_shows_benefits_and_thanks_on_hover(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let minimum = crate::app::main_window_min_size_for_percent(100);
    cx.simulate_resize(minimum);
    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(710), "bottom_status_pro_link");

    let link_bounds = cx
        .debug_bounds("bottom_status_bar_pro_link")
        .expect("expected the Pro link to render without panicking");
    let near_edge = link_bounds.bottom_right() - point(px(1.0), px(1.0));
    cx.simulate_mouse_move(near_edge, None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    let text = crate::view::test_support::tooltip_text(cx, &view).unwrap();
    assert!(text.starts_with(
        "GitComet Pro\n\
         Review and merge pull requests\n\
         Resume agent sessions in History\n\
         Set a Git identity for each project\n"
    ));
    assert!(text.ends_with("Thanks for supporting GitComet!"));
    let bubble = cx.debug_bounds("tooltip_bubble").unwrap();
    let bar = cx.debug_bounds("bottom_status_bar").unwrap();
    let heading = cx.debug_bounds("pro_tooltip_heading").unwrap();
    let card_mark = cx.debug_bounds("pro_tooltip_mark").unwrap();
    let bar_mark = cx.debug_bounds("bottom_status_bar_brand_mark").unwrap();
    let thanks = cx.debug_bounds("pro_tooltip_thanks").unwrap();
    let badge = cx.debug_bounds("pro_tooltip_badge").unwrap();
    assert!(heading.contains(&card_mark.center()));
    assert!(card_mark.right() < badge.left() && badge.right() < heading.right());
    assert!(bar.contains(&bar_mark.center()));
    assert!(bubble.top() < heading.top() && thanks.bottom() < bubble.bottom());
    if let Some(offer) = cx.debug_bounds("pro_tooltip_offer") {
        assert!(heading.bottom() < offer.top() && offer.bottom() < thanks.top());
        assert!(text.contains("30% off"));
        assert!(text.contains("HOLIDAYS_26"));
        assert!(!text.contains("Jan 10, 2027"));
    } else {
        assert!(!text.contains("HOLIDAYS_26"));
    }
    assert!(bubble.left() >= px(0.0) && bubble.right() <= minimum.width);
    assert!(bubble.top() >= px(0.0) && bubble.bottom() < bar.top());
    assert_eq!(bubble.right(), link_bounds.right());
    assert_eq!(
        cx.debug_bounds("bottom_status_bar_pro_link"),
        Some(link_bounds)
    );
    let empty_space = point(bar.left() + bar.size.width * 0.25, bar.center().y);
    cx.simulate_mouse_move(empty_space, None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert!(cx.debug_bounds("tooltip_bubble").is_none());
    assert_eq!(cx.opened_url(), None);

    cx.simulate_click(link_bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.opened_url(),
        Some(crate::view::editions_url().unwrap().to_string())
    );
}

#[gpui::test]
fn bottom_status_bar_pro_link_describes_the_benefits_and_accepts_enter(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    cx.update(|window, _| window.set_a11y_forced(true));
    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(710), "bottom_status_pro_keyboard");

    cx.update(|window, app| {
        let (id, link) = window
            .a11y_tree()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("GitComet Free, Explore Pro"))
            .expect("an accessible Pro link");
        assert_eq!(link.role(), gpui::Role::Link);
        assert!(
            link.description()
                .unwrap()
                .contains("Review and merge pull requests")
        );
        window.perform_a11y_action(*id, gpui::AccessibleAction::Focus, None, app);
    });
    draw_and_drain_test_window(cx);
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.opened_url(),
        Some(crate::view::editions_url().unwrap().to_string())
    );
}

#[gpui::test]
fn bottom_status_bar_brand_mark_stays_square_and_aligned_as_the_edition_link_zooms(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(711), "bottom_status_free_badge_zoom");

    let default_width = debug_width(cx, "bottom_status_bar_pro_link");
    let scale = cx.update(|window, _| window.scale_factor());
    for &zoom in crate::ui_scale::UI_SCALE_PRESETS {
        set_ui_scale_percent_for_test(cx, &view, zoom);
        draw_and_drain_test_window(cx);

        let mark = cx.debug_bounds("bottom_status_bar_brand_mark").unwrap();
        let wordmark = cx.debug_bounds("bottom_status_bar_brand").unwrap();
        let edge = (16. * zoom as f32 / 100. * scale).round();
        assert_eq!(mark, cx.update(|window, _| window.pixel_snap_bounds(mark)));
        assert_eq!(mark.size.width, mark.size.height, "{zoom}%");
        assert_eq!(mark.size.width * scale, px(edge), "{zoom}%");
        assert!((mark.center().y - wordmark.center().y).abs() * scale <= px(0.5));
    }
    let zoomed_width = debug_width(cx, "bottom_status_bar_pro_link");
    assert!(
        zoomed_width > default_width * 1.5,
        "expected the edition link to grow with UI zoom (default={default_width}, zoomed={zoomed_width})"
    );
}

#[gpui::test]
fn bottom_status_bar_branding_opens_discord_and_release_notes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(712), "bottom_status_branding");

    let discord_bounds = cx
        .debug_bounds("bottom_status_bar_discord")
        .expect("expected bottom status bar discord badge bounds");
    cx.simulate_click(discord_bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.opened_url(),
        Some(crate::view::community_url().unwrap().to_string())
    );

    let version_bounds = cx
        .debug_bounds("bottom_status_bar_version")
        .expect("expected bottom status bar version bounds");
    cx.simulate_click(version_bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert_eq!(
        cx.opened_url(),
        Some(crate::view::releases_url().unwrap().to_string())
    );

    let brand_bounds = cx
        .debug_bounds("bottom_status_bar_brand")
        .expect("expected the GitComet wordmark to be visible in the bottom bar");
    assert!(
        version_bounds.origin.x > brand_bounds.origin.x,
        "expected the version number to sit at the bar's trailing end, right of the wordmark"
    );
}

#[gpui::test]
fn bottom_status_bar_brand_opens_the_website_and_shows_a_tooltip(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(713), "bottom_status_brand_link");

    let brand_bounds = cx
        .debug_bounds("bottom_status_bar_brand_link")
        .expect("expected the GitComet mark and wordmark to share one link");
    let brand_center = brand_bounds.center();

    cx.simulate_mouse_move(brand_center, None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        Some("Open gitcomet.dev".into())
    );

    cx.simulate_click(brand_center, Modifiers::default());
    draw_and_drain_test_window(cx);

    assert_eq!(
        cx.opened_url(),
        Some(crate::view::website_url().unwrap().to_string())
    );
    assert!(
        !popover_is_open(cx, &view),
        "expected the wordmark click to leave popovers closed"
    );
}

#[gpui::test]
fn shared_context_menu_rows_fill_the_popover_width(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(710);
    let commit_id = CommitId("1234432112344321".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_shared_context_menu_width",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    open_change_tracking_settings_popover(cx, &view);
    draw_and_drain_test_window(cx);

    assert!(
        popover_is_open(cx, &view),
        "expected the change-tracking settings popover to be open"
    );
    assert_context_menu_entry_fills_popover_width(cx, "context_menu_combine_with_unstaged");
    assert_context_menu_entry_fills_popover_width(cx, "context_menu_show_separate_untracked_block");
}

#[gpui::test]
fn context_menus_grow_wider_with_ui_zoom(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(711);
    let commit_id = CommitId("2233445566778899".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_context_menu_zoom_width",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    open_change_tracking_settings_popover(cx, &view);
    draw_and_drain_test_window(cx);

    let default_width = debug_width(cx, "app_popover");
    assert_context_menu_entry_fills_popover_width(cx, "context_menu_combine_with_unstaged");

    set_ui_scale_percent_for_test(cx, &view, 200);
    draw_and_drain_test_window(cx);

    assert!(
        popover_is_open(cx, &view),
        "expected the change-tracking settings context menu to remain open after zooming"
    );

    let zoomed_width = debug_width(cx, "app_popover");
    assert!(
        zoomed_width > default_width * 1.6,
        "expected the context menu to grow substantially with zoom (default={default_width}, zoomed={zoomed_width})"
    );
    assert_context_menu_entry_fills_popover_width(cx, "context_menu_combine_with_unstaged");
}

#[gpui::test]
fn prompt_popovers_grow_wider_with_ui_zoom(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(712);
    let commit_id = CommitId("3344556677889900".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_prompt_popover_zoom_width",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    open_popover_for_test(
        cx,
        &view,
        PopoverKind::CreateBranchFromRefPrompt {
            repo_id: RepoId(1),
            target: "HEAD".to_string(),
            source_selectable: false,
            name_prefix: String::new(),
        },
    );
    draw_and_drain_test_window(cx);

    let default_width = debug_width(cx, "app_popover");

    set_ui_scale_percent_for_test(cx, &view, 200);
    draw_and_drain_test_window(cx);

    assert!(
        popover_is_open(cx, &view),
        "expected the create-branch popover to remain open after zooming"
    );

    let zoomed_width = debug_width(cx, "app_popover");
    assert!(
        zoomed_width > default_width * 1.6,
        "expected the prompt popover to grow substantially with zoom (default={default_width}, zoomed={zoomed_width})"
    );
}

#[gpui::test]
fn history_horizontal_wheel_does_not_scroll_vertically(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(709);
    let commit_id = CommitId("8877665544332211".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_history_horizontal_wheel",
        std::process::id()
    ));
    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    let commits = (0..160)
        .map(|ix| gitcomet_core::domain::Commit {
            id: CommitId(format!("{ix:040x}").into()),
            parent_ids: gitcomet_core::domain::CommitParentIds::new(),
            summary: format!("Commit {ix:03}").into(),
            author: "Alice".into(),
            time: std::time::SystemTime::UNIX_EPOCH
                + Duration::from_secs(ix.try_into().unwrap_or(0)),
        })
        .collect();
    repo.history_state.log = Loadable::Ready(
        gitcomet_core::domain::LogPage {
            commits,
            next_cursor: None,
        }
        .into(),
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    let (history_bounds, max_offset_y) = cx.update(|_window, app| {
        let pane = view.read(app).main_pane.read(app).history_view.read(app);
        let handle = pane.history_scroll.0.borrow().base_handle.clone();
        (handle.bounds(), handle.max_offset().y)
    });
    let position = history_bounds.center();
    assert!(
        max_offset_y > px(0.0),
        "expected history list to be vertically scrollable"
    );

    let offset_before = cx.update(|_window, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .history_scroll
            .0
            .borrow()
            .base_handle
            .offset()
    });
    cx.simulate_mouse_move(position, None, Modifiers::default());
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(-120.0), px(0.0))),
        ..Default::default()
    });
    draw_and_drain_test_window(cx);
    let offset_after_horizontal = cx.update(|_window, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .history_scroll
            .0
            .borrow()
            .base_handle
            .offset()
    });
    assert_eq!(
        offset_after_horizontal.y, offset_before.y,
        "expected horizontal-only wheel scroll not to move history vertically"
    );

    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
        ..Default::default()
    });
    draw_and_drain_test_window(cx);
    let offset_after_vertical = cx.update(|_window, app| {
        view.read(app)
            .main_pane
            .read(app)
            .history_view
            .read(app)
            .history_scroll
            .0
            .borrow()
            .base_handle
            .offset()
    });
    assert!(
        offset_after_vertical.y < offset_before.y - px(0.5),
        "expected vertical wheel scroll to continue moving history vertically"
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn macos_ui_scale_uses_command_keys_instead_of_scroll(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(708);
    let commit_id = CommitId("8877665544332211".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_macos_keyboard_scale",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        window.activate();
    });
    focus_detached_window_focus(cx);
    draw_and_drain_test_window(cx);

    let position = point(px(320.0), px(240.0));
    let assert_scroll_keeps_scale = |cx: &mut gpui::VisualTestContext, percent| {
        for (control, platform) in [(false, false), (true, false), (false, true), (true, true)] {
            for delta in [
                ScrollDelta::Pixels(point(px(0.0), px(120.0))),
                ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
                ScrollDelta::Lines(point(0.0, 1.0)),
                ScrollDelta::Lines(point(0.0, -1.0)),
            ] {
                cx.simulate_event(ScrollWheelEvent {
                    position,
                    delta,
                    modifiers: Modifiers {
                        control,
                        platform,
                        ..Default::default()
                    },
                    ..Default::default()
                });
                draw_and_drain_test_window(cx);
                assert_eq!(
                    cx.update(|_window, app| view.read(app).ui_scale_percent),
                    percent,
                    "scrolling must preserve macOS window scale (Control={control}, Command={platform})"
                );
            }
        }
    };
    assert_scroll_keeps_scale(cx, 100);
    for (keystroke, percent) in [
        ("cmd-+", 110),
        ("cmd-=", 125),
        ("cmd--", 110),
        ("cmd-0", 100),
    ] {
        cx.simulate_keystrokes(keystroke);
        draw_and_drain_test_window(cx);
        assert_eq!(
            cx.update(|_window, app| view.read(app).ui_scale_percent),
            percent,
            "{keystroke} must scale the macOS window"
        );
        if percent == 125 {
            assert_scroll_keeps_scale(cx, percent);
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn ui_scale_ctrl_scroll_wheel_changes_zoom(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(708);
    let commit_id = CommitId("8877665544332211".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ui_scale_ctrl_scroll",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    let position = point(px(320.0), px(240.0));
    cx.simulate_mouse_move(position, None, Modifiers::default());
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.0), px(120.0))),
        modifiers: Modifiers {
            control: true,
            ..Default::default()
        },
        ..Default::default()
    });
    draw_and_drain_test_window(cx);

    let zoomed_in = cx.update(|_window, app| view.read(app).ui_scale_percent);
    assert_eq!(
        zoomed_in, 110,
        "expected Ctrl/Cmd + wheel up to step the UI zoom to the next preset"
    );

    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
        modifiers: Modifiers {
            control: true,
            ..Default::default()
        },
        ..Default::default()
    });
    draw_and_drain_test_window(cx);

    let zoomed_back_out = cx.update(|_window, app| view.read(app).ui_scale_percent);
    assert_eq!(
        zoomed_back_out, 100,
        "expected Ctrl/Cmd + wheel down to step the UI zoom back to the previous preset"
    );
}

/// A trackpad sends Ctrl/Cmd+scroll as many small pixel deltas; stepping on
/// each one ran a single gesture through every zoom preset.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn ui_scale_smooth_ctrl_scroll_steps_once_per_40_px(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    draw_and_drain_test_window(cx);

    let position = point(px(320.0), px(240.0));
    let wheel = |cx: &mut gpui::VisualTestContext, dy: f32, touch_phase| {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            touch_phase,
        });
        draw_and_drain_test_window(cx);
    };
    let zoom =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, app| view.read(app).ui_scale_percent);
    wheel(cx, 15.0, gpui::TouchPhase::Moved);
    wheel(cx, 15.0, gpui::TouchPhase::Moved);
    assert_eq!(zoom(cx), 100, "30 px is short of a step");
    wheel(cx, 15.0, gpui::TouchPhase::Moved);
    assert_eq!(zoom(cx), 110);
    // macOS starts a gesture with fingers down and no distance yet; the
    // previous gesture's leftover must not carry into the new one.
    wheel(cx, 30.0, gpui::TouchPhase::Moved);
    wheel(cx, 0.0, gpui::TouchPhase::Started);
    wheel(cx, 15.0, gpui::TouchPhase::Moved);
    assert_eq!(zoom(cx), 110, "a new gesture starts from nothing");
}

#[gpui::test]
fn ctrl_s_stages_current_file_and_advances_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70600);
    let commit_id = CommitId("abcdef00112233bb".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_s_stage",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second.clone()],
        &first,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-s");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected Ctrl+S to stage the active file and advance the diff target"
    );
}

#[gpui::test]
fn ctrl_s_stages_last_file_and_clears_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70601);
    let commit_id = CommitId("abcdef00112233cc".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_s_last_file",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-s");
    draw_and_drain_test_window(cx);
    wait_until(
        cx,
        "store diff target to clear after staging last file",
        |cx| {
            cx.update(|_window, app| {
                let snapshot = view.read(app).store.snapshot();
                let Some(repo_id) = snapshot.active_repo else {
                    return false;
                };
                let Some(repo) = snapshot.repos.iter().find(|r| r.id == repo_id) else {
                    return false;
                };
                repo.diff_state.diff_target.is_none()
            })
        },
    );
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        None,
        "expected Ctrl+S on the last unstaged file to stage it and clear the diff target"
    );
}

#[gpui::test]
fn ctrl_shift_c_copies_current_file_path(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70602);
    let commit_id = CommitId("abcdef00112233dd".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_shift_c",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-shift-c");
    draw_and_drain_test_window(cx);

    let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        clipboard_text
            .as_ref()
            .is_some_and(|text| text.contains("src/lib.rs")),
        "expected Ctrl+Shift+C to copy the current file path to clipboard, got: {clipboard_text:?}"
    );
    cx.update(|_, app| {
        let notices = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert_eq!(
            notices,
            [(
                components::ToastKind::Success,
                "Relative path copied to clipboard".to_owned()
            )]
        );
    });
}

#[gpui::test]
fn ctrl_u_in_an_unstaged_diff_opens_discard_confirm_popover(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70603);
    let commit_id = CommitId("abcdef00112233ee".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_d_discard",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));
    focus_diff_panel(cx, &view);

    let is_discard_confirm = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let host = view.read(app).popover_host.read(app);
            matches!(
                host.popover_kind_for_tests(),
                Some(PopoverKind::DiscardChangesConfirm { .. })
            )
        })
    };
    // Ctrl+D sits next to Ctrl+S, so it no longer discards.
    cx.simulate_keystrokes("ctrl-d");
    draw_and_drain_test_window(cx);
    assert!(!is_discard_confirm(cx), "Ctrl+D must not discard");

    cx.simulate_keystrokes("ctrl-u");
    draw_and_drain_test_window(cx);
    assert!(
        is_discard_confirm(cx),
        "expected Ctrl+U to open the DiscardChangesConfirm popover"
    );

    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    assert!(!is_discard_confirm(cx));
    assert!(
        diff_panel_is_focused(cx, &view),
        "cancelling returns the keyboard to the diff"
    );
}

#[gpui::test]
fn ctrl_h_opens_file_history_tab(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70604);
    let commit_id = CommitId("abcdef00112233ff".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_h_history",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-h");
    draw_and_drain_test_window(cx);

    let (selected, target) = cx.update(|_window, app| {
        let view = view.read(app);
        (
            view.sidebar_pane.read(app).file_history_selected,
            view.sidebar_pane
                .read(app)
                .file_history_pane()
                .and_then(|pane| pane.read(app).target()),
        )
    });
    assert!(selected, "expected Ctrl+H to select the History tab");
    assert_eq!(
        target,
        Some((
            repo_id,
            gitcomet_core::domain::HistorySubject::File(path.clone())
        ))
    );
    let focus = cx.update(|_w, app| {
        let pane = view
            .read(app)
            .sidebar_pane
            .read(app)
            .file_history_pane()
            .expect("opened file history")
            .clone();
        let input = pane.read(app).filter_input();
        input.read(app).focus_handle()
    });
    cx.update(|window, _| assert!(focus.is_focused(window), "the filter takes the keys"));
}

#[gpui::test]
fn ctrl_h_opens_file_history_for_a_file_at_a_commit(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70604);
    let commit_id = CommitId("abcdef00112233ff".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_h_history",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );

    repo.diff_state.diff_target = Some(DiffTarget::commit(commit_id.clone(), path.clone()));
    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-h");
    draw_and_drain_test_window(cx);

    let (selected, target) = cx.update(|_window, app| {
        let view = view.read(app);
        (
            view.sidebar_pane.read(app).file_history_selected,
            view.sidebar_pane
                .read(app)
                .file_history_pane()
                .and_then(|pane| pane.read(app).target()),
        )
    });
    assert!(selected, "expected Ctrl+H to select the History tab");
    assert_eq!(
        target,
        Some((
            repo_id,
            gitcomet_core::domain::HistorySubject::File(path.clone())
        ))
    );
}

fn file_history_picker_view<'a>(
    cx: &'a mut gpui::TestAppContext,
    id: u64,
    open_file: Option<&str>,
    tweak: impl FnOnce(&mut RepoState),
) -> (
    gpui::Entity<super::super::GitCometView>,
    &'a mut gpui::VisualTestContext,
    RepoId,
) {
    use gitcomet_core::domain::{FileEntry, FileEntryKind, FileStatus, FileStatusKind};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(id);
    let commit_id = CommitId("abcdef00112233ff".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_palette_history_{id}",
        std::process::id()
    ));
    let p = |s: &str| std::path::PathBuf::from(s);
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[p("src/lib.rs")],
        &p("src/lib.rs"),
    );
    let entry = |path: &str, kind| FileEntry {
        name: path.rsplit('/').next().unwrap().to_string(),
        path: Arc::new(p(path)),
        kind,
        depth: 0,
        ignored: false,
    };
    repo.file_browser.entries = Loadable::Ready(Arc::new(vec![
        entry("src", FileEntryKind::Directory),
        entry("README.md", FileEntryKind::File),
        entry("src/lib.rs", FileEntryKind::File),
        entry("src/main.rs", FileEntryKind::File),
        entry("new.txt", FileEntryKind::File),
    ]));
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![]),
            unstaged: Arc::new(vec![FileStatus {
                path: p("new.txt"),
                kind: FileStatusKind::Untracked,
                conflict: None,
                submodule: None,
            }]),
        }
        .into(),
    );
    repo.diff_state.diff_target = open_file.map(|f| DiffTarget::commit(commit_id, p(f)));
    tweak(&mut repo);
    apply_state(cx, &view, app_state_with_active_repo(repo));
    (view, cx, repo_id)
}

fn picker_rows(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    query: &str,
) -> Vec<String> {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.read(app)
            .file_history_picker_rows_for_tests(query)
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    })
}

fn open_file_picker(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: RepoId,
) {
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.execute_command("file-history", Some(window), cx);
        });
    });
    draw_and_drain_test_window(cx);
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        assert!(matches!(
            host.read(app).popover_kind_for_tests(),
            Some(PopoverKind::FileHistoryFilePicker { repo_id: id }) if id == repo_id
        ));
    });
}

fn picked_history_target(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) -> Option<(RepoId, gitcomet_core::domain::HistorySubject)> {
    cx.update(|_window, app| {
        view.read(app)
            .sidebar_pane
            .read(app)
            .file_history_pane()
            .and_then(|pane| pane.read(app).target())
    })
}

fn type_in_picker(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    text: &str,
) {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        let input = host
            .read(app)
            .file_history_picker_input_for_tests()
            .expect("input");
        input.update(app, |input, cx| input.set_text(text, cx));
    });
}

fn picker_selected(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
) -> Option<usize> {
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.read(app).file_history_picker_selected_for_tests()
    })
}

#[gpui::test]
fn palette_file_history_picker_lists_open_file_first_without_untracked_or_dirs(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, repo_id) = file_history_picker_view(cx, 70604, Some("src/main.rs"), |_| {});
    open_file_picker(cx, &view, repo_id);
    assert_eq!(
        picker_rows(cx, &view, ""),
        ["src/main.rs", "README.md", "src/lib.rs"]
    );
    assert_eq!(picker_rows(cx, &view, "lib"), ["src/lib.rs"]);
    assert_eq!(picker_selected(cx, &view), Some(0));

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    assert_eq!(
        picked_history_target(cx, &view),
        Some((
            repo_id,
            gitcomet_core::domain::HistorySubject::File("src/main.rs".into())
        ))
    );
    let selected = cx.update(|_w, app| view.read(app).sidebar_pane.read(app).file_history_selected);
    assert!(selected);
}

#[gpui::test]
fn palette_file_history_picker_opens_without_open_file_and_picks_filtered_row(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx, repo_id) = file_history_picker_view(cx, 70606, None, |_| {});
    open_file_picker(cx, &view, repo_id);
    assert_eq!(picker_rows(cx, &view, "").len(), 3);
    type_in_picker(cx, &view, "main");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    assert_eq!(
        picked_history_target(cx, &view),
        Some((
            repo_id,
            gitcomet_core::domain::HistorySubject::File("src/main.rs".into())
        ))
    );
}

#[gpui::test]
fn palette_file_history_picker_typing_marks_the_first_match(cx: &mut gpui::TestAppContext) {
    let (view, cx, repo_id) = file_history_picker_view(cx, 70607, None, |_| {});
    open_file_picker(cx, &view, repo_id);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    assert_eq!(picker_selected(cx, &view), Some(1));
    type_in_picker(cx, &view, "src");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    assert_eq!(picker_selected(cx, &view), Some(0));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    assert_eq!(
        picked_history_target(cx, &view),
        Some((
            repo_id,
            gitcomet_core::domain::HistorySubject::File("src/lib.rs".into())
        ))
    );
}

fn file_browser_loads_after_opening(
    cx: &mut gpui::TestAppContext,
    id: u64,
    tweak: impl FnOnce(&mut RepoState),
) -> usize {
    let (view, cx, repo_id) = file_history_picker_view(cx, id, None, tweak);
    open_file_picker(cx, &view, repo_id);
    cx.update(|_w, app| {
        view.read(app)
            .popover_host
            .read(app)
            .file_browser_loads_for_tests()
    })
}

#[gpui::test]
fn palette_file_history_picker_loads_files_when_needed(cx: &mut gpui::TestAppContext) {
    let not_loaded = file_browser_loads_after_opening(cx, 70608, |repo| {
        repo.file_browser.entries = Loadable::NotLoaded;
    });
    assert_eq!(not_loaded, 1);
    let stale = file_browser_loads_after_opening(cx, 70609, |repo| {
        repo.file_browser.stale = true;
    });
    assert_eq!(stale, 1);
    let fresh = file_browser_loads_after_opening(cx, 70610, |_| {});
    assert_eq!(fresh, 0);
}

#[gpui::test]
fn ctrl_shortcuts_do_not_crash_without_diff_target(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70605);
    let commit_id = CommitId("abcdef00112233gg".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_no_diff_target",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: path.clone(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
        }
        .into(),
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-s ctrl-d ctrl-h ctrl-shift-c ctrl-e");
    draw_and_drain_test_window(cx);

    let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());

    assert!(
        clipboard_text.is_none(),
        "expected Ctrl+Shift+C to not copy anything without a diff target, got: {clipboard_text:?}"
    );
}

/// The Open in Code Editor command starts the configured editor on the active
/// repository's folder.
#[cfg(unix)]
#[gpui::test]
fn open_in_code_editor_launches_the_configured_editor_on_the_repository(
    cx: &mut gpui::TestAppContext,
) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    let dir = crate::test_support::canonical_tempdir();
    let workdir = dir.path().join("repo");
    std::fs::create_dir(&workdir).expect("should create the repository folder");
    // The stand-in editor records the path it was started on. It is a shell
    // one-liner rather than a script file, which a concurrent fork could keep
    // open for writing while it is executed.
    let opened = dir.path().join("opened");
    crate::external_editor::set_configured_setting_override(Some(
        gitcomet_state::session::ExternalCodeEditorSetting::Custom {
            executable: std::path::PathBuf::from("/bin/sh"),
            arguments: Some(format!(
                r#"-c 'printf %s "$1" > "$0.tmp" && mv "$0.tmp" "$0"' "{}""#,
                opened.display()
            )),
        },
    ));

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        RepoId(70620),
        &workdir,
        &CommitId("abcdef00112233cc".into()),
        std::slice::from_ref(&path),
        &path,
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));

    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.open_active_repo_in_external_code_editor(cx)
        });
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !opened.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the editor was not started"
        );
        draw_and_drain_test_window(cx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        std::fs::read_to_string(&opened).unwrap(),
        workdir.to_str().unwrap()
    );
    let toasts = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert!(toasts.is_empty(), "{toasts:?}");
}

/// Without a configured editor the command says so instead of launching.
#[gpui::test]
fn open_in_code_editor_without_a_configured_editor_reports_it(cx: &mut gpui::TestAppContext) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(None);
    let dir = crate::test_support::canonical_tempdir();

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        RepoId(70621),
        dir.path(),
        &CommitId("abcdef00112233dd".into()),
        std::slice::from_ref(&path),
        &path,
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));

    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.open_active_repo_in_external_code_editor(cx)
        });
    });
    draw_and_drain_test_window(cx);
    let toasts = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert!(
        toasts.iter().any(|(_, text)| text
            == "Failed to open in code editor: External code editor is not configured"),
        "{toasts:?}"
    );
}

#[gpui::test]
fn ctrl_u_unstages_current_file_and_advances_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70606);
    let commit_id = CommitId("abcdef00112233hh".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_u_unstage",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            unstaged: std::sync::Arc::new(vec![]),
            staged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: first.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Added,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: second.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Added,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );
    let target = DiffTarget::working_tree(first.clone(), DiffArea::Staged);
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff = Loadable::Ready(simple_hunk_diff(target).into());
    repo.diff_state.diff_rev = 1;
    repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);

    cx.simulate_keystrokes("ctrl-u");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected Ctrl+U to unstage the active file and advance the diff target"
    );
}

#[gpui::test]
fn file_history_context_menu_action_opens_the_tab(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(70605);
    let commit_id = CommitId("abcdef00112233ff".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_menu_history",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));
    focus_diff_panel(cx, &view);

    let action_path = path.clone();
    let host = cx.update(|_window, app| view.read(app).popover_host.clone());
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            // A real menu records the diff as its invoker.
            host.open_popover_at(
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path: action_path.clone(),
                },
                point(px(10.0), px(10.0)),
                window,
                cx,
            );
            host.context_menu_activate_action(
                ContextMenuAction::OpenFileHistory {
                    repo_id,
                    subject: gitcomet_core::domain::HistorySubject::File(action_path),
                },
                window,
                cx,
            );
        });
    });
    draw_and_drain_test_window(cx);

    let (selected, target) = cx.update(|_window, app| {
        let view = view.read(app);
        (
            view.sidebar_pane.read(app).file_history_selected,
            view.sidebar_pane
                .read(app)
                .file_history_pane()
                .and_then(|pane| pane.read(app).target()),
        )
    });
    assert!(
        selected,
        "expected the menu action to select the History tab"
    );
    assert_eq!(
        target,
        Some((repo_id, gitcomet_core::domain::HistorySubject::File(path)))
    );
    let focus = cx.update(|_w, app| {
        let pane = view
            .read(app)
            .sidebar_pane
            .read(app)
            .file_history_pane()
            .expect("opened file history")
            .clone();
        let input = pane.read(app).filter_input();
        input.read(app).focus_handle()
    });
    cx.update(|window, _| assert!(focus.is_focused(window), "the filter keeps the keys"));
}

#[gpui::test]
fn bottom_status_bar_edition_link_stays_whole_beside_filesystem_progress(
    cx: &mut gpui::TestAppContext,
) {
    use crate::appearance::{Appearance, UiDensity};
    use gitcomet_core::filesystem::{Operation, Request};

    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    open_repo_for_bottom_status_bar_test(cx, &view, RepoId(712), "bottom_status_crowded");
    let link_at = |cx: &mut gpui::VisualTestContext, density, font, size| {
        cx.simulate_resize(size);
        cx.update(|_, app| {
            gitcomet_ui_kit::globals::set(
                app,
                Appearance {
                    density,
                    ui_font_size_px: font,
                    ..Default::default()
                },
            );
            view.update(app, |view, cx| view.notify_font_preferences_changed(cx));
        });
        draw_and_drain_test_window(cx);
        cx.debug_bounds("bottom_status_bar_pro_link").unwrap()
    };
    let cases = [(UiDensity::Spacious, 24), (UiDensity::Compact, 23)];
    let roomy =
        cases.map(|(density, font)| link_at(cx, density, font, size(px(2400.0), px(560.0))).size);

    // A permanent delete waits for its dialog, so its progress stays up.
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            let request = Request::new(Operation::DeletePermanently {
                sources: vec![std::env::temp_dir().join("gitcomet_crowded_status_bar")],
                confirmed: false,
            });
            view.submit_filesystem_operation(request, None, window, cx);
        })
    });
    let minimum = crate::app::main_window_min_size_for_percent(100);
    for ((density, font), roomy) in cases.into_iter().zip(roomy) {
        let link = link_at(cx, density, font, minimum);
        let bar = cx.debug_bounds("bottom_status_bar").unwrap();
        let zoom = cx.debug_bounds("bottom_status_bar_zoom").unwrap();
        assert!(cx.debug_bounds("filesystem_progress").is_some());
        assert_eq!(link.size, roomy, "{density:?} {font}px");
        assert!(
            zoom.right() <= link.left() && link.right() <= bar.right(),
            "{density:?} {font}px: {link:?} in {bar:?}"
        );
        // A chip that gave way left the row whole, not cut at the bar's edge.
        for chip in ["bottom_status_bar_brand_link", "bottom_status_bar_version"] {
            let chip = cx.debug_bounds(chip).unwrap();
            assert!(
                chip.top() >= bar.bottom()
                    || (link.right() <= chip.left() && chip.right() <= bar.right()),
                "{density:?} {font}px: {chip:?}"
            );
        }
    }
}

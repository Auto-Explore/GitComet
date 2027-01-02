use super::*;

#[gpui::test]
fn the_first_layout_change_in_a_second_window_keeps_an_independent_sidebar_choice(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (a, _) = GitCometView::open_test_window(cx, store, events);
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (b, cx) = GitCometView::open_test_window(cx, store, events);
    let (collapsed, patches) = cx.update(|_, app| {
        take_queued(app);
        let collapsed = a.update(app, |view, cx| {
            view.set_sidebar_collapsed(!view.sidebar_collapsed, cx);
            view.persist_layout(cx);
            view.sidebar_collapsed
        });
        b.update(app, |view, cx| {
            assert_ne!(view.sidebar_collapsed, collapsed);
            view.details_width_design += 24.0;
            view.persist_layout(cx);
        });
        (collapsed, take_queued(app))
    });

    assert_eq!(patches.len(), 2);
    assert_eq!(patches[0].sidebar_collapsed, Some(collapsed));
    assert!(patches[1].details_width.is_some());
    assert_eq!(
        patches[1],
        session::UiSettings {
            details_width: patches[1].details_width,
            ..Default::default()
        }
    );
}

#[gpui::test]
fn interleaved_layout_and_settings_writes_preserve_an_independent_diff_engine(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| open_settings_window(app));
    cx.run_until_parked();
    let settings = cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|w| w.downcast::<SettingsWindowView>())
            .unwrap()
    });

    // Delivery to other windows is deferred. The layout timer can fire while
    // this window still has the old preference.
    let expected_engine = cx.update(|_, app| {
        take_queued(app);
        main.update(app, |root, cx| {
            let old = root.ui_model.read(cx).preferences.diff.engine;
            let next = if old == DiffEngine::Difftastic {
                DiffEngine::LineByLine
            } else {
                DiffEngine::Difftastic
            };
            settings
                .update(cx, |settings, _, cx| {
                    settings.set_diff_engine(next, cx);
                    settings.set_diff_engine(next, cx);
                })
                .unwrap();
            root.sidebar_width_design += 24.0;
            root.persist_layout(cx);
            root.persist_layout(cx);
            next
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    cx.run_until_parked();
    let patches = cx.update(|_, app| take_queued(app));
    assert_eq!(
        patches.len(),
        2,
        "a repeated choice, layout or broadcast must not write again: {patches:?}"
    );
    assert_eq!(
        patches[0],
        session::UiSettings {
            diff_engine: Some(expected_engine.key().to_owned()),
            ..Default::default()
        }
    );
    assert!(patches[1].diff_engine.is_none());
    for patch in patches {
        session::persist_ui_settings_to_path(patch, &path).unwrap();
    }
    let stored = session::load_from_path(&path);
    assert_eq!(stored.diff_engine.as_deref(), Some(expected_engine.key()));
    assert!(stored.sidebar_width.is_some());
}

#[gpui::test]
fn external_commands_appear_at_the_bottom_of_diff_settings(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(
        px(SETTINGS_WINDOW_MIN_WIDTH_PX),
        px(SETTINGS_WINDOW_MIN_HEIGHT_PX),
    ));
    cx.update(|window, app| {
        settings.update(app, |settings, cx| {
            settings.set_expanded_section(Some(SettingsSection::Diff), cx);
            settings.settings_window_scroll.scroll_to_bottom();
        });
        let _ = window.draw(app);
    });
    let [scroll_sync_options, diff, merge] = [
        "settings_window_diff_scroll_sync_list_container",
        "settings_window_external_diff_tool",
        "settings_window_external_merge_tool",
    ]
    .map(|selector| cx.debug_bounds(selector).expect(selector));
    assert!(scroll_sync_options.bottom() <= diff.top());
    assert!(diff.bottom() <= merge.top());
    for selector in [
        "settings_window_external_diff_reset",
        "settings_window_external_merge_reset",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    for search in [
        "external merge command",
        "mergetool",
        "merge.guitool",
        "merge.tool",
        "kdiff3",
    ] {
        assert!(SettingsCategory::Diff.matches_query(search), "{search}");
    }
}

#[gpui::test]
fn external_merge_command_updates_and_resets_independently(cx: &mut gpui::TestAppContext) {
    let merge = r#""/my tools/resolve" $1 $2 $3 -o $4"#;
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(
        px(SETTINGS_WINDOW_MIN_WIDTH_PX),
        px(SETTINGS_WINDOW_MIN_HEIGHT_PX),
    ));
    cx.update(|_, app| {
        settings.update(app, |settings, cx| {
            settings.select_category(SettingsCategory::Diff, cx);
            settings.settings_window_scroll.scroll_to_bottom();
            settings
                .external_diff
                .input
                .update(cx, |input, cx| input.set_text("meld $1 $2", cx));
            settings
                .external_merge
                .input
                .update(cx, |input, cx| input.set_text(merge, cx));
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert_eq!(ExternalTool::Merge.current(app), Some(merge));
        assert_eq!(ExternalTool::Diff.current(app), Some("meld $1 $2"));
        let _ = window.draw(app);
    });
    let reset = cx
        .debug_bounds("settings_window_external_merge_reset")
        .unwrap();
    cx.simulate_click(reset.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(ExternalTool::Merge.current(app), None);
        assert_eq!(settings.read(app).external_merge.input.read(app).text(), "");
        assert_eq!(ExternalTool::Diff.current(app), Some("meld $1 $2"));
    });
}

#[gpui::test]
fn external_diff_settings_apply_immediately_and_can_be_cleared(cx: &mut gpui::TestAppContext) {
    assert!(SettingsCategory::Diff.matches_query("external diff tool"));
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.update(|window, app| {
        settings.update(app, |settings, cx| {
            settings.select_category(SettingsCategory::Diff, cx)
        });
        let _ = window.draw(app);
    });
    assert!(
        cx.debug_bounds("settings_window_external_diff_tool")
            .is_some()
    );
    for (text, expected) in [("meld $1 $2", Some("meld $1 $2")), ("  ", None)] {
        cx.update(|_, app| {
            settings.update(app, |settings, cx| {
                settings
                    .external_diff
                    .input
                    .update(cx, |input, cx| input.set_text(text, cx));
            });
        });
        cx.run_until_parked();
        cx.update(|_, app| assert_eq!(ExternalTool::Diff.current(app), expected));
    }
}

#[gpui::test]
fn external_diff_reset_clears_the_override_and_the_input(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(
        px(SETTINGS_WINDOW_MIN_WIDTH_PX),
        px(SETTINGS_WINDOW_MIN_HEIGHT_PX),
    ));
    cx.update(|_, app| {
        settings.update(app, |settings, cx| {
            settings.select_category(SettingsCategory::Diff, cx);
            settings.settings_window_scroll.scroll_to_bottom();
            settings
                .external_diff
                .input
                .update(cx, |input, cx| input.set_text("meld $1 $2", cx));
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert_eq!(ExternalTool::Diff.current(app), Some("meld $1 $2"));
        let _ = window.draw(app);
    });
    let reset = cx
        .debug_bounds("settings_window_external_diff_reset")
        .expect("Use Git default");
    cx.simulate_click(reset.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(ExternalTool::Diff.current(app), None);
        assert_eq!(settings.read(app).external_diff.input.read(app).text(), "");
    });
}

#[gpui::test]
fn fallback_font_picker_searches_adds_reorders_and_removes_fonts(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings = cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut cx = gpui::VisualTestContext::from_window(*settings.deref(), cx);
    cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(900.0)));
    settings
        .update(&mut cx, |view, _, cx| {
            view.select_category(SettingsCategory::Appearance, cx)
        })
        .unwrap();
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    };
    click(&mut cx, "settings_fallback_fonts");
    for query in ["fira code", "lilex"] {
        settings
            .update(&mut cx, |view, _, cx| {
                view.font_pickers
                    .fallback_search
                    .update(cx, |input, cx| input.set_text(query, cx));
            })
            .unwrap();
        cx.run_until_parked();
        click(&mut cx, "settings_fallback_font_option_0");
    }

    let order = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            crate::font_preferences::current(app)
                .fallback_families()
                .to_vec()
        })
    };
    assert_eq!(order(&mut cx), ["Fira Code", "Lilex"]);
    assert_eq!(
        crate::kit::test_support::hover_tooltip(&mut cx, "settings_fallback_font_Lilex_down")
            .as_deref(),
        Some("This font is already last in the list.")
    );
    click(&mut cx, "settings_fallback_font_Lilex_up");
    assert_eq!(order(&mut cx), ["Lilex", "Fira Code"]);
    click(&mut cx, "settings_fallback_font_Lilex_remove");
    assert_eq!(order(&mut cx), ["Fira Code"]);
}

#[test]
fn settings_dropdown_background_is_darker_than_card_surface() {
    fn brightness(color: gpui::Rgba) -> f32 {
        color.red + color.green + color.blue
    }

    let dark = AppTheme::gitcomet_dark();
    assert!(
        brightness(settings_dropdown_background(dark)) < brightness(dark.colors.surface.raised),
        "dark dropdown surface should be darker than the card surface"
    );

    let light = AppTheme::gitcomet_light();
    assert!(
        brightness(settings_dropdown_background(light)) < brightness(light.colors.surface.raised),
        "light dropdown surface should still read darker than the card surface"
    );
}

#[gpui::test]
fn expanded_settings_sections_render_scrollable_list_containers(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.run_until_parked();
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1800.0)));
    settings_cx.run_until_parked();

    for (section, selector) in [
        (
            SettingsSection::DateFormat,
            "settings_window_date_format_list_container",
        ),
        (
            SettingsSection::UiFont,
            "settings_window_ui_font_list_container",
        ),
        (
            SettingsSection::EditorFont,
            "settings_window_editor_font_list_container",
        ),
        (
            SettingsSection::ExternalCodeEditor,
            "settings_window_external_code_editor_list_container",
        ),
        (
            SettingsSection::Timezone,
            "settings_window_timezone_list_container",
        ),
        (
            SettingsSection::ChangeTracking,
            "settings_window_change_tracking_list_container",
        ),
        (
            SettingsSection::Diff,
            "settings_window_diff_scroll_sync_list_container",
        ),
        (
            SettingsSection::DiffContentMode,
            "settings_window_diff_content_mode_list_container",
        ),
        (
            SettingsSection::AllowedRemoteProtocols,
            "settings_window_remote_protocols_list_container",
        ),
    ] {
        let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
            settings.set_expanded_section(Some(section), cx);
        });
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });

        assert!(
            settings_cx.debug_bounds(selector).is_some(),
            "expected `{selector}` to be rendered for the expanded section"
        );
    }
}

#[gpui::test]
fn settings_choices_fill_their_frame_at_each_density(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(1075.0), px(1800.0)));
    for (zoom, density, font) in [
        (100, UiDensity::Compact, 14),
        (125, UiDensity::Comfortable, 16),
        (90, UiDensity::Spacious, 15),
    ] {
        cx.update(|window, app| {
            settings.update(app, |view, cx| {
                view.apply_ui_scale_percent(zoom, window, cx);
                view.set_density(density, cx);
                view.set_font_size(FontRole::Ui, font, cx);
                view.set_expanded_section(Some(SettingsSection::DateFormat), cx);
            });
        });
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        let frame = cx
            .debug_bounds("settings_window_date_format_list_container")
            .unwrap();
        let rows = [
            "settings_window_date_format_ymd_hm",
            "settings_window_date_format_ymd_hms",
            "settings_window_date_format_dmy_hm",
            "settings_window_date_format_mdy_hm",
        ]
        .map(|selector| cx.debug_bounds(selector).expect(selector));
        assert_eq!(frame.top() + px(1.), rows[0].top());
        assert_eq!(
            frame.bottom() - px(1.),
            rows[3].bottom(),
            "unused space under choices at {zoom}%"
        );
        for pair in rows.windows(2) {
            assert_eq!(pair[0].bottom(), pair[1].top());
        }
        assert_eq!(rows[0].left(), frame.left() + px(1.));
        assert_eq!(rows[0].right(), frame.right() - px(1.));
    }
}

#[gpui::test]
fn settings_choices_are_contiguous_in_static_and_scrolling_lists(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(1075.), px(657.)));
    for (section, first, second) in [
        (
            SettingsSection::DiffEngine,
            "settings_window_diff_engine_line_by_line",
            "settings_window_diff_engine_difftastic",
        ),
        (
            SettingsSection::AllowedRemoteProtocols,
            "settings_window_remote_protocol_https",
            "settings_window_remote_protocol_ssh",
        ),
    ] {
        settings.update(cx, |view, cx| view.set_expanded_section(Some(section), cx));
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        let first = cx.debug_bounds(first).expect(first);
        let second = cx.debug_bounds(second).expect(second);
        assert_eq!(
            first.bottom(),
            second.top(),
            "gap between {section:?} choices"
        );
        assert_eq!(first.size, second.size);
        if section == SettingsSection::AllowedRemoteProtocols {
            let frame = cx
                .debug_bounds("settings_window_remote_protocols_list_container")
                .unwrap();
            let height = frame.size.height - px(2.);
            assert_eq!(height, first.size.height * 5);
            cx.update(|_, app| {
                let scroll = &settings.read(app).remote_protocols_scroll;
                assert_eq!(scroll.0.borrow().base_handle.bounds().size.height, height);
                assert!(uniform_list_vertical_scroll_metrics(scroll).2 > px(0.));
            });
        }
    }
}

#[gpui::test]
fn narrow_settings_wrap_choice_descriptions_without_overlapping(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    settings.update(cx, |view, cx| {
        view.select_category(SettingsCategory::GitActivity, cx)
    });
    let [wide, narrow] = [1120., 620.].map(|width| {
        cx.simulate_resize(size(px(width), px(860.)));
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        let first = cx
            .debug_bounds("settings_window_git_activity_on_start")
            .unwrap();
        let second = cx
            .debug_bounds("settings_window_git_activity_on_failure")
            .unwrap();
        assert_eq!(first.bottom(), second.top());
        first.size.height
    });
    assert!(narrow > wide, "the longer description needs a second line");
}

#[gpui::test]
fn dropdowns_scroll_by_whole_rows_for_lines_and_exact_pixels_for_trackpads(
    cx: &mut gpui::TestAppContext,
) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(1075.), px(657.)));
    settings.update(cx, |view, cx| {
        view.set_expanded_section(Some(SettingsSection::AllowedRemoteProtocols), cx);
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    let row = cx
        .debug_bounds("settings_window_remote_protocol_https")
        .unwrap();
    let position = row.center();
    cx.simulate_mouse_move(position, None, Modifiers::default());
    let mut scroll = |delta| {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta,
            ..Default::default()
        });
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        cx.update(|_, app| {
            uniform_list_vertical_scroll_metrics(&settings.read(app).remote_protocols_scroll).1
        })
    };
    let three_rows = row.size.height * 3;
    assert_eq!(scroll(ScrollDelta::Lines(point(0., -3.))), three_rows);
    assert_eq!(
        scroll(ScrollDelta::Pixels(point(px(0.), px(-7.)))),
        three_rows + px(7.)
    );
}

#[gpui::test]
fn protocol_checkboxes_toggle_independently_from_either_the_box_or_row(
    cx: &mut gpui::TestAppContext,
) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    cx.simulate_resize(size(px(1075.), px(657.)));
    settings.update(cx, |view, cx| {
        view.set_expanded_section(Some(SettingsSection::AllowedRemoteProtocols), cx);
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);
    for (selector, enabled) in [
        ("settings_window_remote_protocol_http_box", true),
        ("settings_window_remote_protocol_http", false),
    ] {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        crate::view::test_support::redraw(cx);
        assert_eq!(
            cx.debug_bounds("settings_window_remote_protocol_http_check")
                .is_some(),
            enabled
        );
        assert!(
            cx.debug_bounds("settings_window_remote_protocol_https_check")
                .is_some()
        );
        cx.update(|_, app| {
            let policy = settings.read(app).remote_url_policy;
            assert_eq!(policy.allows(RemoteProtocol::Http), enabled);
            assert!(policy.allows(RemoteProtocol::Https));
        });
    }
}

#[gpui::test]
fn settings_dropdowns_fit_without_inner_scroll(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.run_until_parked();
    settings_cx.simulate_resize(size(px(SETTINGS_WINDOW_DEFAULT_WIDTH_PX), px(1200.0)));
    settings_cx.run_until_parked();

    for (section, label) in [
        (SettingsSection::DateFormat, "Date time format"),
        (SettingsSection::ChangeTracking, "Untracked files"),
        (SettingsSection::Diff, "Diff scroll sync"),
    ] {
        let _ = settings_window.update(&mut settings_cx, |settings, _window, cx| {
            settings.set_expanded_section(Some(section), cx);
        });
        settings_cx.run_until_parked();
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });

        let max_offset = settings_window
            .update(&mut settings_cx, |settings, _window, _cx| match section {
                SettingsSection::DateFormat => {
                    uniform_list_vertical_scroll_metrics(&settings.date_format_scroll).2
                }
                SettingsSection::ChangeTracking => {
                    uniform_list_vertical_scroll_metrics(&settings.change_tracking_scroll).2
                }
                SettingsSection::Diff => {
                    uniform_list_vertical_scroll_metrics(&settings.diff_scroll_sync_scroll).2
                }
                _ => px(0.0),
            })
            .expect("settings window should remain readable");

        assert_eq!(
            max_offset,
            px(0.0),
            "expected the {label} dropdown to fit without inner scroll"
        );
    }
}

#[gpui::test]
fn non_macos_settings_window_renders_custom_chrome_controls(cx: &mut gpui::TestAppContext) {
    if cfg!(target_os = "macos") {
        return;
    }
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });

    for selector in [
        "titlebar_drag",
        "titlebar_win_min",
        "titlebar_win_max",
        "titlebar_win_close",
    ] {
        assert!(
            settings_cx.debug_bounds(selector).is_some(),
            "expected `{selector}` in debug bounds"
        );
    }
}

#[gpui::test]
fn hidden_window_controls_keep_only_close_in_settings_chrome(cx: &mut gpui::TestAppContext) {
    if cfg!(target_os = "macos") {
        return;
    }
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        crate::kit::window_chrome::controls::set_current(
            app,
            crate::kit::window_chrome::controls::WindowControlsMode::Hide,
        );
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });

    assert!(settings_cx.debug_bounds("titlebar_win_min").is_none());
    assert!(settings_cx.debug_bounds("titlebar_win_max").is_none());
    assert!(settings_cx.debug_bounds("titlebar_win_close").is_some());
}

#[gpui::test]
fn linux_settings_window_close_button_closes_only_the_settings_window(
    cx: &mut gpui::TestAppContext,
) {
    if !cfg!(any(target_os = "linux", target_os = "freebsd")) {
        return;
    }
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        assert_eq!(app.windows().len(), 2, "expected main + settings windows");
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), cx);
    settings_cx.run_until_parked();
    settings_cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let close_bounds = settings_cx
        .debug_bounds("titlebar_win_close")
        .expect("expected settings window close control bounds");
    settings_cx.simulate_mouse_move(close_bounds.center(), None, Modifiers::default());
    settings_cx.simulate_mouse_down(
        close_bounds.center(),
        MouseButton::Left,
        Modifiers::default(),
    );
    settings_cx.simulate_mouse_up(
        close_bounds.center(),
        MouseButton::Left,
        Modifiers::default(),
    );
    settings_cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            app.windows().len(),
            1,
            "expected the settings close control to close only the settings window"
        );
        assert!(
            app.windows()
                .into_iter()
                .all(|window| window.downcast::<SettingsWindowView>().is_none()),
            "expected the settings window to be removed"
        );
    });
}

#[gpui::test]
fn show_timezone_toggle_defers_main_window_update(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let next_show_timezone = cx.update(|_window, app| {
        !settings_window
            .read_with(app, |settings, _cx| settings.show_timezone)
            .expect("settings window should be readable")
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_show_timezone(next_show_timezone, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "settings window toggle should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            crate::view::test_support::show_timezone(main_view.read(app)),
            next_show_timezone
        );
        assert_eq!(
            settings_window
                .read_with(app, |settings, _cx| settings.show_timezone)
                .expect("settings window should remain readable"),
            next_show_timezone
        );
    });
}

#[gpui::test]
fn repo_tab_close_button_toggle_hides_the_hovered_tab_close_button(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::{AppState, Loadable, RepoId, RepoState};

    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);
    let repos = [1, 2].map(|id| {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            gitcomet_core::domain::RepoSpec {
                workdir: format!("/tmp/close-button-repo-{id}").into(),
            },
        );
        repo.open = Loadable::Ready(());
        repo
    });
    let state = AppState {
        active_repo: Some(RepoId(1)),
        repos: repos.into(),
        ..AppState::test_default()
    };
    cx.update(|_window, app| {
        main_view.update(app, |view, cx| {
            crate::view::test_support::push_test_state(view, std::sync::Arc::new(state), cx)
        });
    });
    cx.run_until_parked();
    crate::view::test_support::redraw(cx);

    let hover_inactive_tab = |cx: &mut gpui::VisualTestContext| {
        let tab = cx.debug_bounds("repo_tab_2").expect("inactive tab renders");
        cx.simulate_mouse_move(tab.center(), None, Modifiers::default());
        crate::view::test_support::redraw(cx);
        cx.debug_bounds("repo_tab_close_2").is_some()
    };
    assert!(
        hover_inactive_tab(cx),
        "a hovered tab shows its close button by default"
    );

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            assert!(settings.show_repo_tab_close_button);
            settings.set_show_repo_tab_close_button(false, cx);
            assert_eq!(last_queued(cx).show_repo_tab_close_button, Some(false));
        });
    });
    cx.run_until_parked();

    cx.update(|_window, app| {
        assert!(
            !main_view
                .read(app)
                .ui_model
                .read(app)
                .preferences
                .appearance
                .show_repo_tab_close_button
        );
    });
    cx.simulate_mouse_move(gpui::point(px(1.0), px(400.0)), None, Modifiers::default());
    assert!(
        !hover_inactive_tab(cx),
        "the close button stays hidden once the setting is off"
    );
    assert!(
        cx.debug_bounds("repo_tab_label_2").is_some(),
        "hiding the close button keeps the tab itself"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_show_repo_tab_close_button(true, cx);
        });
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(gpui::point(px(1.0), px(400.0)), None, Modifiers::default());
    assert!(
        hover_inactive_tab(cx),
        "turning the setting back on restores the close button"
    );
}

#[gpui::test]
fn change_tracking_setting_defers_main_window_update(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let next_view = cx.update(|_window, app| {
        let current = settings_window
            .read_with(app, |settings, _cx| settings.change_tracking_view)
            .expect("settings window should be readable");
        match current {
            ChangeTrackingView::Combined => ChangeTrackingView::SplitUntracked,
            ChangeTrackingView::SplitUntracked => ChangeTrackingView::Combined,
        }
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_change_tracking_view(next_view, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "change tracking update should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            crate::view::test_support::change_tracking_view(main_view.read(app)),
            next_view
        );
        assert_eq!(
            settings_window
                .read_with(app, |settings, _cx| settings.change_tracking_view)
                .expect("settings window should remain readable"),
            next_view
        );
    });
}

#[gpui::test]
fn diff_scroll_sync_setting_defers_main_window_update(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let next_mode = cx.update(|_window, app| {
        let current = settings_window
            .read_with(app, |settings, _cx| settings.diff_scroll_sync)
            .expect("settings window should be readable");
        match current {
            DiffScrollSync::Both => DiffScrollSync::Vertical,
            DiffScrollSync::Vertical => DiffScrollSync::Horizontal,
            DiffScrollSync::Horizontal => DiffScrollSync::None,
            DiffScrollSync::None => DiffScrollSync::Both,
        }
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_diff_scroll_sync(next_mode, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "diff scroll sync update should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            crate::view::test_support::diff_scroll_sync(main_view.read(app)),
            next_mode
        );
        assert_eq!(
            settings_window
                .read_with(app, |settings, _cx| settings.diff_scroll_sync)
                .expect("settings window should remain readable"),
            next_mode
        );
    });
}

#[gpui::test]
fn diff_content_mode_setting_defers_main_window_update(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let next_mode = cx.update(|_window, app| {
        let current = settings_window
            .read_with(app, |settings, _cx| settings.diff_content_mode)
            .expect("settings window should be readable");
        match current {
            DiffContentMode::Full => DiffContentMode::Collapsed,
            DiffContentMode::Collapsed => DiffContentMode::Full,
        }
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_diff_content_mode(next_mode, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "diff content mode update should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            crate::view::test_support::diff_content_mode(main_view.read(app)),
            next_mode
        );
        assert_eq!(
            settings_window
                .read_with(app, |settings, _cx| settings.diff_content_mode)
                .expect("settings window should remain readable"),
            next_mode
        );
    });
}

#[gpui::test]
fn diff_whitespace_mode_setting_defers_main_window_update(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let next_mode = cx.update(|_window, app| {
        let current = settings_window
            .read_with(app, |settings, _cx| settings.diff_whitespace_mode)
            .expect("settings window should be readable");
        current.toggled()
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_diff_whitespace_mode(next_mode, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "diff whitespace mode update should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert_eq!(
            crate::view::test_support::diff_whitespace_mode(main_view.read(app)),
            next_mode
        );
        assert_eq!(
            settings_window
                .read_with(app, |settings, _cx| settings.diff_whitespace_mode)
                .expect("settings window should remain readable"),
            next_mode
        );
    });
}

#[gpui::test]
fn diff_case_mode_setting_reaches_the_main_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let modes = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let view = main_view.read(app);
            (
                settings_window
                    .read_with(app, |settings, _cx| settings.diff_case_mode)
                    .expect("settings window should be readable"),
                crate::view::test_support::diff_case_mode(view, app),
                view.diff_pane().read(app).diff_comparison.case,
            )
        })
    };
    assert_eq!(
        modes(cx),
        (
            DiffCaseMode::Sensitive,
            DiffCaseMode::Sensitive,
            DiffCaseMode::Sensitive
        ),
        "case-sensitive comparison is the default"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_diff_case_mode(DiffCaseMode::Ignore, cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(
        modes(cx),
        (
            DiffCaseMode::Ignore,
            DiffCaseMode::Ignore,
            DiffCaseMode::Ignore
        )
    );
}

#[gpui::test]
fn diff_lens_setting_reaches_the_main_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let lens = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let view = main_view.read(app);
            (
                settings_window
                    .read_with(app, |settings, _cx| settings.diff_lens)
                    .expect("settings window should be readable"),
                crate::view::test_support::diff_lens(view, app),
                view.diff_pane().read(app).diff_lens.enabled,
            )
        })
    };
    assert_eq!(
        lens(cx),
        (false, false, false),
        "the Diff Lens is off by default"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_diff_lens(true, cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(lens(cx), (true, true, true));
}

#[gpui::test]
fn auto_save_file_edits_toggle_reaches_the_main_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    cx.update(|_window, app| {
        assert!(
            !main_view
                .read(app)
                .diff_renderer
                .read(app)
                .auto_save_file_edits,
            "auto-save is off until it is turned on"
        );
    });

    // Nested inside a `GitCometView` update, as the deferral regression
    // tests do: the settings window must not re-enter the main view.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_auto_save_file_edits(true, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "the auto-save toggle should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert!(
            main_view
                .read(app)
                .diff_renderer
                .read(app)
                .auto_save_file_edits,
            "the pane that owns the editor must see the new value"
        );
        assert!(
            settings_window
                .read_with(app, |settings, _cx| settings.auto_save_file_edits)
                .expect("settings window should remain readable")
        );
    });
}

#[gpui::test]
fn open_next_file_toggle_reaches_the_diff_pane(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let pane_value = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            main_view
                .read(app)
                .diff_renderer
                .read(app)
                .open_next_file_after_last_change
        })
    };
    assert!(pane_value(cx), "on until it is turned off");

    cx.update(|_window, app| {
        main_view.update(app, |_view, cx| {
            let _ = settings_window.update(cx, |settings, _window, cx| {
                settings.set_open_next_file_after_last_change(false, cx);
            });
        });
    });
    cx.run_until_parked();

    assert!(!pane_value(cx), "the diff pane must see the new value");
    cx.update(|_window, app| {
        assert!(
            !settings_window
                .read_with(app, |settings, _cx| settings
                    .open_next_file_after_last_change)
                .expect("settings window should remain readable")
        );
    });
}

#[gpui::test]
fn commit_limits_apply_to_both_editors_on_enter_and_blur(cx: &mut gpui::TestAppContext) {
    cx.update(crate::app::bind_text_input_keys_for_test);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (main, _) = GitCometView::open_test_window(cx, store, events);
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    let columns = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let pane = main.read(app).details_pane.read(app);
            [
                &pane.commit_message_editor,
                &pane.commit_reword_message_editor,
            ]
            .map(|editor| {
                let input = editor.read(app).input().read(app);
                (input.guide_column(), input.hard_wrap_column())
            })
        })
    };
    settings.update_in(cx, |settings, window, cx| {
        window.activate();
        settings.select_category(SettingsCategory::ChangeTracking, cx);
        assert_eq!(settings.commit_summary_warning_input.read(cx).text(), "50");
        assert_eq!(settings.commit_line_limit_input.read(cx).text(), "72");
        settings
            .commit_summary_warning_input
            .update(cx, |input, cx| input.set_text("60", cx));
        settings.commit_line_limit_input.update(cx, |input, cx| {
            input.set_text("90", cx);
            window.focus(&input.focus_handle(), cx);
        });
    });
    crate::test_support::refresh_and_draw(cx);
    assert_eq!(columns(cx), [(Some(72), Some(72)); 2]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(columns(cx), [(Some(90), Some(90)); 2]);
    settings.update_in(cx, |settings, window, cx| {
        let patch = last_queued(cx);
        assert_eq!(patch.commit_summary_warning, Some(60));
        assert_eq!(patch.commit_line_limit, Some(90));
        assert_eq!(patch.commit_message_auto_wrap, None);
        settings.set_commit_message_auto_wrap(false, cx);
        settings
            .commit_line_limit_input
            .update(cx, |input, cx| input.set_text("80", cx));
        window.focus(&settings.search_input.read(cx).focus_handle(), cx);
    });
    cx.run_until_parked();
    assert_eq!(columns(cx), [(Some(80), None); 2]);
    settings.update(cx, |settings, cx| {
        settings.set_commit_message_auto_wrap(true, cx)
    });
    cx.run_until_parked();
    assert_eq!(columns(cx), [(Some(80), Some(80)); 2]);
}

#[gpui::test]
fn invalid_commit_limits_keep_the_saved_values(cx: &mut gpui::TestAppContext) {
    let (settings, cx) = cx.add_window_view(SettingsWindowView::new);
    settings.update(cx, |settings, cx| {
        settings.select_category(SettingsCategory::ChangeTracking, cx);
        take_queued(cx);
        for (warning, limit) in [("0", "72"), ("50", ""), ("73", "72"), ("1.5", "80")] {
            settings
                .commit_summary_warning_input
                .update(cx, |input, cx| input.set_text(warning, cx));
            settings
                .commit_line_limit_input
                .update(cx, |input, cx| input.set_text(limit, cx));
            settings.apply_commit_limits(cx);
            assert!(settings.commit_limit_error.is_some());
            assert_eq!(
                settings.commit_message_limits,
                CommitMessageLimits::default()
            );
        }
        assert!(take_queued(cx).is_empty());
    });
    assert!(SettingsCategory::ChangeTracking.matches_query("commit summary"));
    for width in [
        SETTINGS_WINDOW_MIN_WIDTH_PX,
        SETTINGS_WINDOW_DEFAULT_WIDTH_PX,
    ] {
        cx.simulate_resize(gpui::size(px(width), px(SETTINGS_WINDOW_DEFAULT_HEIGHT_PX)));
        crate::test_support::refresh_and_draw(cx);
        assert!(
            cx.debug_bounds("settings_window_commit_limit_error")
                .is_some()
        );
        for (label, value) in [
            (
                "settings_window_commit_summary_warning_label",
                "settings_window_commit_summary_warning_value",
            ),
            (
                "settings_window_commit_line_limit_label",
                "settings_window_commit_line_limit_value",
            ),
        ] {
            let label = cx.debug_bounds(label).unwrap();
            let value = cx.debug_bounds(value).unwrap();
            assert!(label.right() < value.left());
            assert!(value.size.width >= px(NUMBER_INPUT_WIDTH_PX));
        }
    }
}

#[gpui::test]
fn commit_message_auto_wrap_setting_reaches_the_commit_editors(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    let wrap_columns = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let pane = main_view.read(app).details_pane.read(app);
            [
                &pane.commit_message_editor,
                &pane.commit_reword_message_editor,
            ]
            .map(|editor| editor.read(app).input().read(app).hard_wrap_column())
        })
    };
    assert_eq!(
        wrap_columns(cx),
        [Some(72), Some(72)],
        "on until turned off"
    );

    cx.update(|_window, app| {
        main_view.update(app, |_view, cx| {
            let _ = settings_window.update(cx, |settings, _window, cx| {
                settings.set_commit_message_auto_wrap(false, cx);
            });
        });
    });
    cx.run_until_parked();

    assert_eq!(wrap_columns(cx), [None, None], "both editors stop wrapping");
}

/// Every layout and sort is offered, under the label the lists' own menus use.
#[test]
fn changed_file_list_options_cover_every_layout_and_sort() {
    assert_eq!(
        FILE_LIST_LAYOUT_OPTIONS
            .iter()
            .map(|(_, layout, _)| *layout)
            .collect::<Vec<_>>(),
        FileListLayout::ALL.to_vec()
    );
    assert_eq!(
        FILE_LIST_SORT_OPTIONS
            .iter()
            .map(|(_, sort, _)| *sort)
            .collect::<Vec<_>>(),
        crate::view::rows::CommitFileSort::ALL.to_vec()
    );
    for sort in crate::view::rows::CommitFileSort::ALL {
        assert_eq!(
            crate::view::rows::CommitFileSort::from_key(sort.key()),
            Some(sort)
        );
    }
}

#[gpui::test]
fn changed_file_list_defaults_reach_the_main_window(cx: &mut gpui::TestAppContext) {
    use crate::view::rows::CommitFileSort;
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    cx.update(|_window, app| {
        main_view.update(app, |view, cx| {
            view.details_pane.update(cx, |pane, cx| {
                pane.set_status_file_sort(
                    StatusSection::Unstaged,
                    CommitFileSort::PathDescending,
                    cx,
                )
            });
        });
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_file_list_layout(FileListLayout::Groups, cx);
            settings.set_file_list_sort(CommitFileSort::Edits, cx);
        });
    });
    cx.run_until_parked();

    cx.update(|_window, app| {
        let pane = main_view.read(app).details_pane.read(app);
        assert_eq!(pane.file_list_layout, FileListLayout::Groups);
        assert_eq!(pane.commit_file_sort, CommitFileSort::Edits);
        assert_eq!(
            pane.status_file_sort_for(StatusSection::Unstaged),
            CommitFileSort::Edits,
            "the new default replaces a sort chosen by hand"
        );
        assert_eq!(
            pane.status_file_sort_for(StatusSection::Untracked),
            CommitFileSort::Edits
        );
        assert_eq!(
            crate::view::FileListDefaults::current(app),
            crate::view::FileListDefaults {
                layout: FileListLayout::Groups,
                sort: CommitFileSort::Edits,
            }
        );
    });
}

#[gpui::test]
fn remote_prune_toggle_reaches_the_global_store_setting(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    assert!(
        store
            .snapshot()
            .remote_settings
            .prune_deleted_remote_branches_on_fetch,
        "remote pruning should default to enabled"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_prune_deleted_remote_branches_on_fetch(false, cx);
        });
    });
    wait_for_store(
        cx,
        &store,
        "the Remotes setting to reach the store",
        |state| !state.remote_settings.prune_deleted_remote_branches_on_fetch,
    );
}

#[gpui::test]
fn pull_fetch_scope_toggle_reaches_the_store_and_survives_the_prune_toggle(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::services::PullFetchScope;

    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();
    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    assert_eq!(
        store.snapshot().remote_settings.pull_fetch_scope,
        PullFetchScope::UpstreamBranch,
        "Pull fetches only the upstream branch by default"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_pull_fetch_scope(PullFetchScope::AllBranches, cx);
        });
    });
    wait_for_store(
        cx,
        &store,
        "the pull fetch scope to reach the store",
        |state| state.remote_settings.pull_fetch_scope == PullFetchScope::AllBranches,
    );
    assert_eq!(
        cx.update(|_, app| last_queued(app).pull_fetch_all_branches),
        Some(true)
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_prune_deleted_remote_branches_on_fetch(false, cx);
        });
    });
    wait_for_store(
        cx,
        &store,
        "the prune setting to reach the store",
        |state| !state.remote_settings.prune_deleted_remote_branches_on_fetch,
    );
    assert_eq!(
        store.snapshot().remote_settings.pull_fetch_scope,
        PullFetchScope::AllBranches,
        "changing pruning must keep the pull fetch scope"
    );
}

#[gpui::test]
fn maintenance_toggle_reaches_the_store_and_withdraws_cards(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let mut seeded = (*store.snapshot()).clone();
    let mut repo = gitcomet_state::model::RepoState::new_opening(
        gitcomet_state::model::RepoId(1),
        gitcomet_core::domain::RepoSpec {
            workdir: PathBuf::from("/tmp/maintenance-toggle"),
        },
    );
    repo.maintenance.recommended = true;
    seeded.repos.push(repo);
    store.replace_snapshot_for_test(std::sync::Arc::new(seeded));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    wait_for_store(
        cx,
        &store,
        "the default setting to reach the store",
        |state| state.maintenance_settings.recommend && state.repos[0].maintenance.recommended,
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_recommend_repo_maintenance(false, cx);
        });
    });
    wait_for_store(
        cx,
        &store,
        "the Maintenance setting to reach the store",
        |state| {
            !state.maintenance_settings.recommend
                && state.repos.iter().all(|repo| !repo.maintenance.recommended)
        },
    );
}

#[gpui::test]
fn submodule_follow_toggle_reaches_the_store(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) = GitCometView::open_test_window(cx, store.clone(), events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });
    wait_for_store(
        cx,
        &store,
        "the default setting to reach the store",
        |state| state.submodule_settings.follow_pointers,
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_follow_submodule_pointers(false, cx);
        });
    });
    wait_for_store(
        cx,
        &store,
        "the submodule setting to reach the store",
        |state| !state.submodule_settings.follow_pointers,
    );
}

#[gpui::test]
fn files_follow_toggle_reaches_the_global_store_setting(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    assert!(
        store
            .snapshot()
            .file_browser_settings
            .follow_selected_commit,
        "following the selected commit should default to enabled"
    );

    cx.update(|_window, app| {
        let _ = settings_window.update(app, |settings, _window, cx| {
            settings.set_files_follow_selected_commit(false, cx);
        });
    });
    cx.run_until_parked();

    // GPUI parking only drains its executor; the store has a separate worker.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while store
        .snapshot()
        .file_browser_settings
        .follow_selected_commit
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    assert!(
        !store
            .snapshot()
            .file_browser_settings
            .follow_selected_commit,
        "the Git log setting should update the global store setting"
    );
}

#[gpui::test]
fn allowed_remote_protocol_toggle_reaches_the_main_window_and_store(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let observed_store = store.clone();
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    cx.update(|_window, app| {
        let settings_policy = settings_window
            .read_with(app, |settings, _cx| settings.remote_url_policy)
            .expect("settings window should remain readable");
        assert_eq!(settings_policy, RemoteUrlPolicy::default());
        assert!(!settings_policy.allows(RemoteProtocol::Http));
        assert_eq!(main_view.read(app).remote_url_policy, settings_policy);
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.toggle_remote_protocol(RemoteProtocol::Http, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "the protocol toggle should not re-enter GitCometView updates"
    );

    cx.run_until_parked();
    cx.update(|_window, app| {
        assert!(
            main_view
                .read(app)
                .remote_url_policy
                .allows(RemoteProtocol::Http)
        );
        assert!(
            settings_window
                .read_with(app, |settings, _cx| settings
                    .remote_url_policy
                    .allows(RemoteProtocol::Http))
                .expect("settings window should remain readable")
        );
    });
    wait_for_store(
        cx,
        &observed_store,
        "the protocol policy to reach the store",
        |state| state.remote_url_policy.allows(RemoteProtocol::Http),
    );
}

#[gpui::test]
fn diff_render_settings_update_main_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
        open_settings_window(app);
    });
    cx.run_until_parked();

    let settings_window = cx.update(|_window, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("settings window should be open")
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cx.update(|_window, app| {
            main_view.update(app, |_view, cx| {
                let _ = settings_window.update(cx, |settings, _window, cx| {
                    settings.set_diff_reveal_whitespace_chars(true, cx);
                    settings.set_diff_word_wrap(true, cx);
                    settings.set_diff_show_line_numbers(false, cx);
                });
            });
        });
    }));
    assert!(
        result.is_ok(),
        "diff render setting updates should not re-enter GitCometView updates"
    );

    cx.run_until_parked();

    cx.update(|_window, app| {
        assert!(crate::view::test_support::diff_reveal_whitespace_chars(
            main_view.read(app)
        ));
        assert!(crate::view::test_support::diff_word_wrap(
            main_view.read(app)
        ));
        assert!(!crate::view::test_support::diff_show_line_numbers(
            main_view.read(app)
        ));
        assert!(
            settings_window
                .read_with(app, |settings, _cx| settings.diff_reveal_whitespace_chars)
                .expect("settings window should remain readable")
        );
        assert!(
            settings_window
                .read_with(app, |settings, _cx| settings.diff_word_wrap)
                .expect("settings window should remain readable")
        );
        assert!(
            !settings_window
                .read_with(app, |settings, _cx| settings.diff_show_line_numbers)
                .expect("settings window should remain readable")
        );
    });
}

#[test]
fn signature_verification_is_discoverable_in_settings_search() {
    for query in ["signature", "Verify commit signatures", "verification"] {
        assert!(
            SettingsCategory::GitLog.matches_query(query),
            "query: {query}"
        );
    }
}

#[gpui::test]
fn graph_gradient_toggle_updates_every_main_window(cx: &mut gpui::TestAppContext) {
    for query in ["graph gradient", "fade", "glow"] {
        assert!(SettingsCategory::GitLog.matches_query(query));
    }
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, first_cx) = GitCometView::open_test_window(cx, store, events);
    first_cx.update(|_, app| open_settings_window(app));
    first_cx.run_until_parked();
    let settings_window = first_cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (second, second_cx) = GitCometView::open_test_window(cx, store, events);
    second_cx.update(|_, app| {
        for (view, opacity) in [(&first, 0.35), (&second, 0.0)] {
            view.update(app, |view, cx| {
                let mut theme = view.theme;
                theme.graph_fade_opacity = opacity;
                view.set_theme(theme, cx);
            });
        }
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), second_cx);
    settings_cx.simulate_resize(size(px(720.0), px(1200.0)));
    settings_window
        .update(&mut settings_cx, |settings, _, cx| {
            settings.select_category(SettingsCategory::GitLog, cx);
            settings.set_history_show_graph_gradient(true, cx);
        })
        .unwrap();
    settings_cx.run_until_parked();
    for enabled in [false, true] {
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let toggle = settings_cx
            .debug_bounds("settings_window_git_log_show_graph_gradient")
            .expect("graph gradient toggle");
        settings_cx.simulate_click(toggle.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_window
            .update(&mut settings_cx, |settings, _, cx| {
                assert_eq!(settings.history_show_graph_gradient, enabled);
                assert_eq!(last_queued(cx).history_show_graph_gradient, Some(enabled));
            })
            .unwrap();
        settings_cx.update(|_, app| {
            for (view, opacity) in [(&first, 0.35), (&second, 0.0)] {
                let root = view.read(app);
                assert_eq!(
                    root.ui_model
                        .read(app)
                        .preferences
                        .history
                        .show_graph_gradient,
                    enabled
                );
                let history = root.main_pane.read(app).history_view.read(app);
                assert_eq!(history.history_show_graph_gradient, enabled);
                let theme = AppTheme::for_window(app, root.window_handle.window_id()).unwrap();
                assert_eq!(theme.graph_fade_opacity, opacity);
                assert!(history.history_show_graph);
            }
        });
    }
}

#[gpui::test]
fn italic_comments_toggle_restyles_every_main_window(cx: &mut gpui::TestAppContext) {
    for query in ["italic", "Render comments as italic", "comments"] {
        assert!(
            SettingsCategory::Diff.matches_query(query),
            "query: {query}"
        );
    }
    let (first, second, settings_window, mut settings_cx) =
        diff_settings_beside_two_main_windows(cx);
    for enabled in [true, false] {
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let toggle = settings_cx
            .debug_bounds("settings_window_diff_italic_comments")
            .expect("italic comments toggle");
        settings_cx.simulate_click(toggle.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_window
            .update(&mut settings_cx, |settings, _, cx| {
                assert_eq!(settings.appearance_metrics.italic_comments, enabled);
                assert_eq!(last_queued(cx).italic_comments, Some(enabled));
            })
            .unwrap();
        settings_cx.update(|_, app| {
            for view in [&first, &second] {
                let root = view.read(app);
                crate::view::test_support::assert_italic_comments(root, app, enabled);
                let window_theme =
                    AppTheme::for_window(app, root.window_handle.window_id()).unwrap();
                assert_eq!(window_theme.metrics.italic_comments, enabled);
            }
        });
    }
}

#[gpui::test]
fn diff_colors_choice_recolors_every_open_window(cx: &mut gpui::TestAppContext) {
    for query in ["Diff colors", "Orange and blue", "palette", "color blind"] {
        assert!(
            SettingsCategory::Diff.matches_query(query),
            "query: {query}"
        );
    }
    let (first, second, settings_window, mut settings_cx) =
        diff_settings_beside_two_main_windows(cx);
    for (palette, choice) in [
        (
            DiffPalette::OrangeBlue,
            "settings_window_diff_palette_orange_blue",
        ),
        (
            DiffPalette::RedGreen,
            "settings_window_diff_palette_red_green",
        ),
    ] {
        for selector in ["settings_window_diff_palette", choice] {
            settings_cx.update(|window, app| {
                let _ = window.draw(app);
            });
            let row = settings_cx.debug_bounds(selector).expect(selector);
            settings_cx.simulate_click(row.center(), Modifiers::default());
            settings_cx.run_until_parked();
        }
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        settings_window
            .update(&mut settings_cx, |settings, window, cx| {
                assert_eq!(settings.appearance_metrics.diff_palette, palette);
                assert_eq!(settings.expanded_section, None);
                assert_eq!(last_queued(cx).diff_palette.as_deref(), Some(palette.key()));
                let drawn = AppTheme::for_window(cx, window.window_handle().window_id()).unwrap();
                assert_eq!(drawn, settings.theme);
                assert_eq!(drawn, drawn.with_appearance(settings.appearance_metrics));
            })
            .unwrap();
        settings_cx.update(|_, app| {
            for view in [&first, &second] {
                crate::view::test_support::assert_diff_palette(view.read(app), app, palette);
            }
        });
    }
}

/// Two main windows and a settings window showing the Diff card, with the
/// settings window's context.
fn diff_settings_beside_two_main_windows(
    cx: &mut gpui::TestAppContext,
) -> (
    Entity<GitCometView>,
    Entity<GitCometView>,
    gpui::WindowHandle<SettingsWindowView>,
    gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, first_cx) = GitCometView::open_test_window(cx, store, events);
    first_cx.update(|_, app| open_settings_window(app));
    first_cx.run_until_parked();
    let settings_window = first_cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (second, second_cx) = GitCometView::open_test_window(cx, store, events);
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), second_cx);
    settings_cx.simulate_resize(size(px(720.0), px(1200.0)));
    settings_window
        .update(&mut settings_cx, |settings, _, cx| {
            settings.select_category(SettingsCategory::Diff, cx);
        })
        .unwrap();
    settings_cx.run_until_parked();
    (first, second, settings_window, settings_cx)
}

#[gpui::test]
fn group_worktree_tabs_switch_updates_each_open_window(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::RepoTabMode;
    let (first_store, first_events) = AppStore::new_test(Arc::new(TestBackend));
    let (second_store, second_events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, _) = cx.add_window_view(|window, cx| {
        GitCometView::new(first_store, first_events, None, window, cx)
    });
    let (second, second_cx) = cx.add_window_view(|window, cx| {
        GitCometView::new(second_store, second_events, None, window, cx)
    });
    second_cx.update(|_, app| open_settings_window(app));
    second_cx.run_until_parked();
    let settings = second_cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings.deref(), second_cx);
    settings_cx.simulate_resize(size(px(720.0), px(1200.0)));
    settings
        .update(&mut settings_cx, |settings, _, cx| {
            settings.select_category(SettingsCategory::Appearance, cx);
        })
        .unwrap();
    let mut windows = vec![first, second];
    for mode in [RepoTabMode::Flat, RepoTabMode::Grouped] {
        settings_cx.run_until_parked();
        settings
            .update(&mut settings_cx, |settings, _, _| {
                settings.settings_window_scroll.scroll_to_bottom();
            })
            .unwrap();
        crate::view::test_support::redraw(&mut settings_cx);
        let row = settings_cx
            .debug_bounds("settings_window_group_worktree_tabs")
            .expect("grouping switch");
        assert!(row.top() > px(0.0) && row.bottom() <= px(1200.0), "{row:?}");
        settings_cx.simulate_click(row.center(), Modifiers::default());
        settings_cx.run_until_parked();
        let grouped = mode == RepoTabMode::Grouped;
        settings
            .update(&mut settings_cx, |settings, _, cx| {
                assert_eq!(settings.group_worktree_tabs, grouped);
                assert_eq!(
                    last_queued(cx),
                    &session::UiSettings {
                        group_worktree_tabs: Some(grouped),
                        ..Default::default()
                    }
                );
            })
            .unwrap();
        if !grouped {
            let (store, events) = AppStore::new_test(Arc::new(TestBackend));
            let (third, _) = GitCometView::open_test_window(cx, store, events);
            windows.push(third);
        }
        for view in &windows {
            crate::view::test_support::drain_store_worker(view, &mut settings_cx);
            settings_cx.update(|_, app| {
                let root = view.read(app);
                assert_eq!(root.store.snapshot().repo_tab_mode, mode);
                assert_eq!(
                    root.ui_model
                        .read(app)
                        .preferences
                        .appearance
                        .group_worktree_tabs,
                    grouped
                );
            });
        }
    }
}

#[gpui::test]
fn git_activity_auto_open_options_update_every_main_window(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::GitActivityAutoOpen;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, first_cx) = GitCometView::open_test_window(cx, store, events);
    first_cx.update(|_, app| open_settings_window(app));
    first_cx.run_until_parked();
    let settings_window = first_cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (second, second_cx) = GitCometView::open_test_window(cx, store, events);
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), second_cx);
    settings_cx.simulate_resize(size(px(720.0), px(1200.0)));
    settings_window
        .update(&mut settings_cx, |settings, _, cx| {
            assert_eq!(
                settings.git_activity_auto_open,
                GitActivityAutoOpen::OnStart
            );
            settings.select_category(SettingsCategory::GitActivity, cx);
        })
        .unwrap();
    settings_cx.run_until_parked();
    for (mode, selector) in [
        (
            GitActivityAutoOpen::OnFailure,
            "settings_window_git_activity_on_failure",
        ),
        (
            GitActivityAutoOpen::Never,
            "settings_window_git_activity_never",
        ),
        (
            GitActivityAutoOpen::OnStart,
            "settings_window_git_activity_on_start",
        ),
    ] {
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let option = settings_cx
            .debug_bounds(selector)
            .expect("Git activity option");
        settings_cx.simulate_click(option.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_window
            .update(&mut settings_cx, |settings, _, cx| {
                assert_eq!(settings.git_activity_auto_open, mode);
                assert_eq!(last_queued(cx).git_activity_auto_open, Some(mode));
            })
            .unwrap();
        settings_cx.update(|_, app| {
            for view in [&first, &second] {
                assert_eq!(
                    view.read(app)
                        .ui_model
                        .read(app)
                        .preferences
                        .activity
                        .auto_open,
                    mode
                );
            }
        });
    }
}

#[gpui::test]
fn history_branch_names_options_update_every_main_window(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (first, first_cx) = GitCometView::open_test_window(cx, store, events);
    first_cx.update(|_, app| open_settings_window(app));
    first_cx.run_until_parked();
    let settings_window = first_cx.update(|_, app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (second, second_cx) = GitCometView::open_test_window(cx, store, events);
    let mut settings_cx = gpui::VisualTestContext::from_window(*settings_window.deref(), second_cx);
    settings_cx.simulate_resize(size(px(720.0), px(1200.0)));
    settings_window
        .update(&mut settings_cx, |settings, _, cx| {
            assert_eq!(
                settings.history_branch_names,
                HistoryBranchNamesMode::SeparateColumn
            );
            settings.set_expanded_section(Some(SettingsSection::GitLogBranchNames), cx);
        })
        .unwrap();
    settings_cx.run_until_parked();
    for (mode, selector) in [
        (
            HistoryBranchNamesMode::Inline,
            "settings_window_git_log_branch_names_inline",
        ),
        (
            HistoryBranchNamesMode::SeparateColumn,
            "settings_window_git_log_branch_names_separate",
        ),
    ] {
        settings_cx.update(|window, app| {
            let _ = window.draw(app);
        });
        let option = settings_cx
            .debug_bounds(selector)
            .expect("branch names option");
        settings_cx.simulate_click(option.center(), Modifiers::default());
        settings_cx.run_until_parked();
        settings_window
            .update(&mut settings_cx, |settings, _, cx| {
                assert_eq!(settings.history_branch_names, mode);
                assert_eq!(
                    last_queued(cx).history_branch_names.as_deref(),
                    Some(mode.key())
                );
            })
            .unwrap();
        settings_cx.update(|_, app| {
            for view in [&first, &second] {
                let root = view.read(app);
                assert_eq!(
                    root.ui_model.read(app).preferences.history.branch_names,
                    mode
                );
                let history = root.main_pane.read(app).history_view.read(app);
                assert_eq!(history.history_branch_names, mode);
                assert_eq!(
                    history.history_ref_column_width(),
                    if mode == HistoryBranchNamesMode::Inline {
                        px(0.0)
                    } else {
                        history.history_col_branch
                    }
                );
            }
        });
    }
}

#[gpui::test]
fn repository_wrap_survives_a_stale_settings_window_and_a_merge_menu_change(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| open_settings_window(app));
    cx.run_until_parked();
    let renderer = crate::view::test_support::diff_renderer(cx, &main);
    let (wrap, engine, advance) = cx.update(|_, app| {
        let settings = app
            .windows()
            .into_iter()
            .find_map(|w| w.downcast::<SettingsWindowView>())
            .unwrap();
        let stale = settings
            .read_with(app, |settings, _| settings.diff_word_wrap)
            .unwrap();
        let wrap = !stale;
        take_queued(app);
        let advance = main.update(app, |root, cx| {
            root.set_diff_word_wrap(wrap, cx);
            root.set_diff_word_wrap(wrap, cx);
            renderer.update(cx, |renderer, cx| {
                let advance = !renderer.mergetool_auto_advance;
                renderer.set_mergetool_auto_advance_and_persist(advance, cx);
                renderer.set_mergetool_auto_advance_and_persist(advance, cx);
                advance
            })
        });
        let engine = settings
            .update(app, |settings, _, cx| {
                assert_eq!(settings.diff_word_wrap, stale);
                let mode = if settings.diff_engine == DiffEngine::Difftastic {
                    DiffEngine::LineByLine
                } else {
                    DiffEngine::Difftastic
                };
                settings.set_diff_engine(mode, cx);
                mode
            })
            .unwrap();
        (wrap, engine, advance)
    });
    cx.run_until_parked();
    let patches = cx.update(|_, app| take_queued(app));
    assert_eq!(patches.len(), 3);
    for expected in [
        session::UiSettings {
            diff_word_wrap: Some(wrap),
            ..Default::default()
        },
        session::UiSettings {
            diff_engine: Some(engine.key().into()),
            ..Default::default()
        },
        session::UiSettings {
            mergetool_auto_advance: Some(advance),
            ..Default::default()
        },
    ] {
        assert!(patches.contains(&expected), "{patches:?}");
    }
}

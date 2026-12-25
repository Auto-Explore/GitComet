use super::*;
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use gitcomet_ui_kit::test_support::{refresh_and_draw, use_real_text_backend};
use gpui::{TestAppContext, size};

fn setup(cx: &mut TestAppContext) -> &mut VisualTestContext {
    use_real_text_backend(cx);
    cx.update(gallery::bind_keys);
    let (_, cx) = cx.open_view(Gallery::new);
    cx.simulate_resize(size(px(1280.), px(900.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    refresh_and_draw(cx);
    cx
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_click(bounds.center(), Default::default());
    refresh_and_draw(cx);
}

#[gpui::test]
fn sidebar_opens_each_preview_across_themes_and_densities(cx: &mut TestAppContext) {
    let cx = setup(cx);
    let examples = [
        ("Buttons", "sample-Danger-Disabled"),
        ("Actions and bars", "Pull-menu"),
        ("Text inputs", "reveal"),
        ("Quick search", "demo_input_slot"),
        ("Pickers", "picker_prompt_item_0"),
        ("Menus and dialogs", "open-dialog"),
        ("Settings", "layout"),
        ("Tabs and navigation", "layout_flat"),
        ("Lists and scrolling", "Scrollbars and minimap"),
        ("Text and layout", "column-grip"),
        ("Badges and links", "message-links"),
        ("Feedback and states", "Toasts"),
        ("Icons", "Interface icons"),
        ("Terminal", "colors"),
        ("Media previews", "image_format_strip"),
    ];
    assert_eq!(PAGES.len(), examples.len());
    for (theme, density) in [
        ("gitcomet_dark", "compact"),
        ("gitcomet_light", "spacious"),
        ("amber_dark", "comfortable"),
    ] {
        click(cx, "choose-theme");
        click(cx, theme);
        click(cx, density);
        for (page, selector) in examples {
            click(cx, page);
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{page} should show {selector} in {theme}"
            );
        }
    }
}

#[gpui::test]
fn type_name_opens_its_preview_and_the_filter_can_recover_from_no_results(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "component-filter");
    cx.simulate_input("splitbutton");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("Buttons").is_none());
    cx.simulate_keystrokes("enter");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("SplitButton").is_some());
    cx.simulate_input("xyz");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("Actions and bars").is_none());
    click(cx, "clear-filter");
    assert!(cx.debug_bounds("Buttons").is_some());
    assert!(cx.debug_bounds("SplitButton").is_some());
}

#[gpui::test]
fn zoom_at_minimum_size_keeps_navigation_and_appearance_reachable(cx: &mut TestAppContext) {
    let cx = setup(cx);
    cx.simulate_resize(size(px(820.), px(560.)));
    refresh_and_draw(cx);
    click(cx, "zoom-in");
    click(cx, "browse");
    click(cx, "Text inputs");
    assert!(cx.debug_bounds("reveal").is_some());
    click(cx, "choose-theme");
    click(cx, "spacious");
    click(cx, "gitcomet_light");
    cx.update(|_, cx| {
        let theme = AppTheme::current(cx);
        assert!(!theme.is_dark);
        assert_eq!(theme.metrics.density, UiDensity::Spacious);
    });
    click(cx, "browse");
    click(cx, "zoom-reset");
    cx.simulate_keystrokes("escape");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("browse").is_none());
    assert!(cx.debug_bounds("component-filter").is_some());
}

#[gpui::test]
fn settings_rows_center_their_contents_at_each_density(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Settings");
    click(cx, "tree");
    for density in ["compact", "comfortable", "spacious"] {
        click(cx, density);
        for (row, label, value) in [
            ("wrap", "wrap_label", "wrap_track"),
            ("sync", "sync_label", "sync_track"),
            ("layout", "layout_label", "layout_value"),
            ("density-info", "density-info_label", "density-info_value"),
        ] {
            let center = cx.debug_bounds(row).unwrap().center().y;
            for part in [label, value] {
                let part_center = cx.debug_bounds(part).unwrap().center().y;
                assert!(
                    (center - part_center).abs() <= px(1.),
                    "{density} {part} at {part_center:?}, row at {center:?}"
                );
            }
        }
        let link = cx.debug_bounds("help").unwrap();
        let label = cx.debug_bounds("help_label").unwrap();
        let value = cx.debug_bounds("help_value").unwrap();
        let icon = cx.debug_bounds("help_icon").unwrap();
        let top = label.top() - link.top();
        let bottom = link.bottom() - value.bottom();
        assert!(
            (top - bottom).abs() <= px(1.),
            "{density} link insets {top:?} and {bottom:?}"
        );
        assert!(
            (value.center().y - icon.center().y).abs() <= px(1.),
            "{density} link icon"
        );
    }
}

#[gpui::test]
fn selecting_a_layout_collapses_the_options_and_reset_restores_them(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Settings");
    click(cx, "tree");
    assert!(cx.debug_bounds("groups").is_none());
    click(cx, "reset");
    assert!(cx.debug_bounds("groups").is_some());
}

#[gpui::test]
fn picker_shortcuts_scale_with_zoom_and_keep_the_same_height_across_densities(
    cx: &mut TestAppContext,
) {
    let cx = setup(cx);
    click(cx, "Pickers");
    for density in ["compact", "comfortable", "spacious"] {
        click(cx, density);
        let hint = cx.debug_bounds("picker_prompt_selected_hint_0").unwrap();
        assert_eq!(hint.size.height, px(16.), "{density}");
    }
    cx.update(|window, cx| {
        ui_scale::set_window_percent(cx, window.window_handle().window_id(), Some(150));
        ui_scale::apply_to_window(window, 150);
    });
    refresh_and_draw(cx);
    let hint = cx.debug_bounds("picker_prompt_selected_hint_0").unwrap();
    assert_eq!(hint.size.height, px(24.));
}

#[gpui::test]
fn filtering_then_removing_uses_the_original_item_even_when_it_is_displayed_first(
    cx: &mut TestAppContext,
) {
    let cx = setup(cx);
    click(cx, "Pickers");
    click(cx, "picker_prompt_query");
    cx.simulate_input("design");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("picker_prompt_selected_hint_1").is_some());
    assert!(cx.debug_bounds("picker_prompt_item_0").is_none());
    cx.simulate_keystrokes("enter");
    refresh_and_draw(cx);
    assert!(
        cx.debug_bounds("picker_prompt_item_trailing_check_1")
            .is_some()
    );
    click(cx, "picker_prompt_item_remove_1");
    assert!(cx.debug_bounds("picker_prompt_item_1").is_none());
    click(cx, "picker_prompt_query");
    cx.simulate_keystrokes("escape");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("picker_prompt_item_remove_0").is_some());
    assert!(
        cx.debug_bounds("picker_prompt_item_trailing_check_1")
            .is_none()
    );
}

#[gpui::test]
fn removing_an_earlier_picker_row_preserves_the_marked_repository(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Pickers");
    click(cx, "picker_prompt_item_1");
    assert!(
        cx.debug_bounds("picker_prompt_item_trailing_check_1")
            .is_some()
    );
    let first = cx.debug_bounds("picker_prompt_item_0").unwrap();
    cx.simulate_mouse_move(first.center(), None, Default::default());
    refresh_and_draw(cx);
    click(cx, "picker_prompt_item_remove_0");
    assert!(
        cx.debug_bounds("picker_prompt_item_trailing_check_0")
            .is_some()
    );
    assert!(cx.debug_bounds("picker_prompt_item_remove_1").is_none());
}

#[gpui::test]
fn closing_the_last_visible_repository_keeps_a_tab_and_allows_reopening(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Tabs and navigation");
    click(cx, "media");
    click(cx, "close-repo");
    assert!(cx.debug_bounds("media").is_none());
    click(cx, "close-repo");
    assert!(cx.debug_bounds("ui-kit").is_none());
    assert!(cx.debug_bounds("close-repo").is_none());
    click(cx, "add-repo");
    assert!(cx.debug_bounds("ui-kit").is_some());
    assert!(cx.debug_bounds("close-repo").is_some());
}

#[gpui::test]
fn right_click_opens_layout_choices_without_cycling_the_layout(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Tabs and navigation");
    click(cx, "layout_flat");
    right_click(cx, "layout_tree");
    assert!(cx.debug_bounds("example-popup").is_some());
    assert!(cx.debug_bounds("layout_tree").is_some());
    click(cx, "usage");
    assert!(cx.debug_bounds("example-popup").is_none());
    assert!(cx.debug_bounds("usage-notes").is_some());
}

fn right_click(cx: &mut VisualTestContext, selector: &'static str) {
    let center = cx.debug_bounds(selector).unwrap().center();
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, Default::default());
    refresh_and_draw(cx);
}

#[gpui::test]
fn bar_tab_menu_updates_the_layout_in_the_panel_header(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Tabs and navigation");
    click(cx, "layout-tab");
    click(cx, "choose-groups");
    assert!(cx.debug_bounds("example-popup").is_none());
    assert!(cx.debug_bounds("layout_groups").is_some());
}

#[gpui::test]
fn escape_dismisses_the_right_click_menu_without_changing_layout(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Tabs and navigation");
    right_click(cx, "layout_flat");
    assert!(cx.debug_bounds("example-popup").is_some());
    cx.simulate_keystrokes("escape");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("example-popup").is_none());
    assert!(cx.debug_bounds("layout_flat").is_some());
}

#[gpui::test]
fn the_gallery_compares_both_images_and_resets_the_grid_and_layout(cx: &mut TestAppContext) {
    use gitcomet_ui_media::image_preview::{CompareMode, Preferences};
    let cx = setup(cx);
    click(cx, "Media previews");
    click(cx, "image_grid");
    click(cx, "image_compare_swipe");
    assert!(cx.debug_bounds("image_swipe_divider").is_some());
    click(cx, "image_compare_onion");
    assert!(cx.debug_bounds("image_onion_opacity").is_some());
    let prefs = cx.update(|_, cx| Preferences::current(cx));
    assert!(prefs.transparency_grid);
    assert_eq!(prefs.compare, CompareMode::Onion);
    click(cx, "reset");
    assert!(cx.debug_bounds("image_link").is_some());
    assert!(cx.debug_bounds("image_onion").is_none());
    assert_eq!(
        cx.update(|_, cx| Preferences::current(cx)),
        Preferences::default()
    );
}

#[gpui::test]
fn pixel_sampling_disables_filters_until_smoothing_is_available(cx: &mut TestAppContext) {
    use gitcomet_ui_media::image_preview::{ImageSamplingMode, ImageSmoothFilter, Preferences};
    let cx = setup(cx);
    click(cx, "Media previews");
    let prefs = |cx: &mut VisualTestContext| cx.update(|_, app| Preferences::current(app));
    click(cx, "image_sampling");
    click(cx, "sampling-Pixels");
    let pixels = prefs(cx);
    assert_eq!(pixels.mode, ImageSamplingMode::Pixels);
    click(cx, "image_sampling");
    click(cx, "sampling-Hann");
    assert_eq!(prefs(cx), pixels);
    assert!(cx.debug_bounds("example-popup").is_some());
    click(cx, "sampling-Smooth");
    click(cx, "image_sampling");
    click(cx, "sampling-Hann");
    assert_eq!(prefs(cx).filter, ImageSmoothFilter::Hann);
    assert!(cx.debug_bounds("example-popup").is_none());
    click(cx, "reset");
    assert_eq!(prefs(cx), Preferences::default());
}

#[gpui::test]
fn clipped_menu_paths_reveal_their_text_until_the_pointer_leaves(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Menus and dialogs");
    let path = cx.debug_bounds("sample-menu-path").unwrap();
    cx.simulate_mouse_move(path.center(), None, Default::default());
    cx.run_until_parked();
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("tooltip_content").is_some());
    let dialog = cx.debug_bounds("open-dialog").unwrap();
    cx.simulate_mouse_move(dialog.center(), None, Default::default());
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("tooltip_content").is_none());
}

#[gpui::test]
fn escape_dismisses_the_sample_dialog_then_the_theme_picker(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Menus and dialogs");
    click(cx, "open-dialog");
    assert!(cx.debug_bounds("cancel").is_some());
    let hint = cx.debug_bounds("cancel-hint").expect("Escape shortcut");
    assert_eq!(hint.size.height, px(16.));
    cx.simulate_keystrokes("escape");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("cancel-hint").is_none());
    assert!(cx.debug_bounds("open-dialog").is_some());
    click(cx, "choose-theme");
    assert!(cx.debug_bounds("gitcomet_light").is_some());
    cx.simulate_keystrokes("escape");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("gitcomet_light").is_none());
}

#[gpui::test]
fn split_actions_only_open_menus_from_the_arrow(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Actions and bars");
    for (action, arrow) in [("Pull", "Pull-menu"), ("Commit", "Commit-menu")] {
        click(cx, action);
        assert!(cx.debug_bounds("example-popup").is_none());
        click(cx, arrow);
        assert!(cx.debug_bounds("example-popup").is_some());
        cx.simulate_keystrokes("escape");
        refresh_and_draw(cx);
        assert!(cx.debug_bounds("example-popup").is_none());
    }
}

#[gpui::test]
fn fixed_text_keeps_its_natural_width_when_the_parent_clips_it(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Text and layout");
    let growing = cx.debug_bounds("end-End").unwrap();
    click(cx, "Fixed");
    let fixed = cx.debug_bounds("end-End").unwrap();
    assert!(fixed.left() > growing.left(), "{growing:?} -> {fixed:?}");
    click(cx, "Grow");
    assert_eq!(cx.debug_bounds("end-End").unwrap(), growing);
}

#[gpui::test]
fn resizing_a_squeezed_column_starts_at_its_visible_width(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Text and layout");
    cx.simulate_resize(size(px(820.), px(900.)));
    cx.update(|window, cx| {
        ui_scale::set_window_percent(cx, window.window_handle().window_id(), Some(200));
        ui_scale::apply_to_window(window, 200);
    });
    refresh_and_draw(cx);
    let grip = cx.debug_bounds("column-grip").unwrap();
    let start = gpui::point(grip.center().x, grip.top() + px(20.));
    let end = start - gpui::point(px(40.), px(0.));
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(start, left, Default::default());
    refresh_and_draw(cx);
    cx.simulate_mouse_move(end, Some(left), Default::default());
    cx.simulate_mouse_up(end, left, Default::default());
    refresh_and_draw(cx);
    let moved = cx.debug_bounds("column-grip").unwrap();
    assert!(
        (moved.center().x - end.x).abs() <= px(1.),
        "{grip:?} -> {moved:?}"
    );
}

#[gpui::test]
fn floating_search_reopens_with_newline_and_navigation_controls(cx: &mut TestAppContext) {
    let cx = setup(cx);
    click(cx, "Quick search");
    click(cx, "demo_close");
    assert!(cx.debug_bounds("demo_input_slot").is_none());
    click(cx, "Floating");
    assert!(cx.debug_bounds("demo_newline").is_some());
    click(cx, "demo_input_slot");
    cx.simulate_keystrokes("enter");
    refresh_and_draw(cx);
    assert!(cx.debug_bounds("demo_next").is_some());
}

#[test]
fn usage_separates_nested_controls_and_ignores_test_code() {
    let source = r#"
        fn toolbar() {
            components::Button::new("x", "X")
                .selected(active)
                .start_slot(svg_icon("folder", fg, size))
                .on_click(theme, cx, move |_, _, _, _| refresh())
                .debug_selector(|| "x".to_string());
            ActionButton::new("save");
        }
        #[cfg(test)]
        mod checks { fn render() { Button::new("skip", ""); } }
        #[cfg(not(test))]
        fn editor() { TextInputOptions { read_only: true, ..Default::default() }; }
        fn search() { kit::QuickSearchBar::<Self>::new("search", state, status).floating(); }
    "#;
    let mut buffer = Vec::new();
    let mut parser = usage::parser().unwrap();
    usage::scan(
        &mut parser,
        "view.rs",
        source,
        &[
            "Button::new",
            "svg_icon",
            "TextInputOptions",
            "QuickSearchBar::new",
        ]
        .into(),
        &mut buffer,
    )
    .unwrap();
    let rows = String::from_utf8(buffer).unwrap();
    assert_eq!(
        rows.lines().collect::<Vec<_>>(),
        [
            "view.rs:3\ttoolbar\tButton::new\t(\"x\", \"X\")\t.selected(active).start_slot(svg_icon(\"folder\", fg, size)).on_click(theme, cx, …).debug_selector(|| \"x\".to_string())",
            "view.rs:5\ttoolbar\tsvg_icon\t(\"folder\", fg, size)\t",
            "view.rs:13\teditor\tTextInputOptions\tread_only: true\t",
            "view.rs:14\tsearch\tQuickSearchBar::new\t(\"search\", state, status)\t.floating()",
        ]
    );
}

#[test]
fn usage_attributes_delegating_constructors_to_their_own_type() {
    let source = r#"
        impl ui::SplitButton {
            fn action_menu() { Self::from_buttons(left, right); }
            fn from_buttons() { Self::new(left, right).style(style); }
        }
        impl<V> From<V> for controls::Field<V> {
            fn from(value: V) -> Self { Self::new(value) }
        }
        impl Unrelated {
            fn fallback() { Self::new("other"); }
        }
    "#;
    let mut buffer = Vec::new();
    usage::scan(
        &mut usage::parser().unwrap(),
        "view.rs",
        source,
        &[
            "SplitButton::new",
            "SplitButton::from_buttons",
            "Field::new",
        ]
        .into(),
        &mut buffer,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(buffer)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "view.rs:3\taction_menu\tSplitButton::from_buttons\t(left, right)\t",
            "view.rs:4\tfrom_buttons\tSplitButton::new\t(left, right)\t.style(style)",
            "view.rs:7\tfrom\tField::new\t(value)\t",
        ]
    );
}

#[test]
fn usage_preserves_labels_and_gestures_next_to_callbacks() {
    let src = r#"
        fn render() {
            ActionButton::new(
                "stage",
                action.label(),
                move |(), cx| stage(cx),
            )
            .enabled(
                !is_bare
                    && self.file_editor_is_dirty()
                    && !self.file_editor_loading()
                    && self.file_editor_key().is_some(),
            )
            .on_pointer_click(MouseButton::Right, cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                if !disabled {
                    this.open_menu(event.position, window, cx);
                }
            }));
        }
    "#;
    let mut buffer = Vec::new();
    usage::scan(
        &mut usage::parser().unwrap(),
        "view.rs",
        src,
        &["ActionButton::new"].into(),
        &mut buffer,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(buffer).unwrap(),
        "view.rs:3\trender\tActionButton::new\t(\"stage\", action.label(), …)\t.enabled(!is_bare && self.file_editor_is_dirty() && !self.file_editor_loading() && self.file_editor_key().is_some()).on_pointer_click(MouseButton::Right, …)\n",
    );
}

#[test]
fn usage_finds_later_setters_in_platform_code() {
    let src = r#"
        #[cfg(any(test, target_os = "linux"))]
        fn mount() { field
            .set_read_only(true, cx); }
        #[cfg(not(any(test, feature = "benchmarks")))]
        fn update() { field.set_read_only(false, cx); }
        #[cfg(any(test, feature = "test-support"))]
        fn probe() { field.set_read_only(true, cx); }
        #[cfg(all(unix, test))]
        fn helper() { field.set_read_only(true, cx); }
    "#;
    let mut buffer = Vec::new();
    usage::scan(
        &mut usage::parser().unwrap(),
        "view.rs",
        src,
        &[".set_read_only"].into(),
        &mut buffer,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(buffer)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "view.rs:4\tmount\t.set_read_only\t(true, cx)\t",
            "view.rs:6\tupdate\t.set_read_only\t(false, cx)\t",
        ]
    );
}

#[test]
fn usage_keeps_source_files_separate_from_tests_and_examples() {
    assert!(usage::in_scope("crates/ui/src/view.rs"));
    assert!(!usage::in_scope(
        "crates/ui/examples/component-gallery/main.rs"
    ));
    assert!(!usage::in_scope("crates/ui/src/view/tests/buttons.rs"));
    assert!(!usage::in_scope("crates/ui/src/view/button_tests.rs"));
    assert!(!usage::in_scope("crates/ui/src/view/test_support.rs"));
}

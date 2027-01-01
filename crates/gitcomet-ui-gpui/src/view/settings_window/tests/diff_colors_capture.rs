//! GPU captures of the Diff settings' Diff colors row, closed and open, for
//! looking at rather than asserting.

use super::*;

#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders the settings window using the native text backend and a GPU"]
fn diff_colors_setting_visual_capture() {
    let directory =
        PathBuf::from(std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"));
    std::fs::create_dir_all(&directory).unwrap();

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
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    cx.open_window(size(px(900.0), px(600.0)), |window, app| {
        app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
    })
    .unwrap();
    cx.update(open_settings_window);
    cx.run_until_parked();
    let settings = cx.update(|app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .expect("the settings window")
    });
    cx.update_window(settings.into(), |_, window, app| {
        // A headless resize only stores the size; the layout follows the report.
        window.resize(size(px(900.0), px(1100.0)));
        window.bounds_changed(app);
    })
    .unwrap();

    for (theme_name, theme) in [
        ("gitcomet-dark", AppTheme::gitcomet_dark()),
        ("gitcomet-light", AppTheme::gitcomet_light()),
    ] {
        for (state, expanded) in [("closed", false), ("open", true)] {
            settings
                .update(&mut cx, |view, _, cx| {
                    view.theme = theme.with_appearance(view.appearance_metrics);
                    view.select_category(SettingsCategory::Diff, cx);
                    view.expanded_section = expanded.then_some(SettingsSection::DiffPalette);
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            cx.update_window(settings.into(), |_, window, app| {
                window.refresh();
                let _ = window.draw(app);
            })
            .unwrap();
            cx.capture_screenshot(settings.into())
                .unwrap()
                .save(directory.join(format!("settings-diff-colors-{theme_name}-{state}.png")))
                .unwrap();
        }
    }
}

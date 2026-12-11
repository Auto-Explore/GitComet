use super::*;

#[test]
fn diff_render_defaults_from_session_wrapper() {
    let session_file = unique_session_file("diff-defaults");
    gitcomet_state::session::persist_ui_settings_to_path(
        gitcomet_state::session::UiSettings {
            diff_reveal_whitespace_chars: Some(true),
            diff_word_wrap: Some(true),
            diff_show_line_numbers: Some(false),
            ..Default::default()
        },
        &session_file,
    )
    .expect("seed diff defaults session");

    run_subtest_with_session_env(
        "diff_render_defaults_from_session_subprocess",
        &session_file,
    );
}

#[gpui::test]
fn diff_render_defaults_from_session_subprocess(cx: &mut gpui::TestAppContext) {
    if std::env::var_os(SESSION_SUBTEST_ENV).is_none() {
        return;
    }
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (main_view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));

    cx.update(|_window, app| {
        let view = main_view.read(app);
        assert!(crate::view::test_support::diff_reveal_whitespace_chars(
            view
        ));
        assert!(crate::view::test_support::diff_word_wrap(view));
        assert!(!crate::view::test_support::diff_show_line_numbers(view));
        assert!(view.diff_renderer.read(app).reveal_whitespace_chars);
        assert!(view.diff_renderer.read(app).diff_word_wrap);
        assert!(!view.diff_renderer.read(app).diff_show_line_numbers);
    });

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
fn settings_window_saves_only_in_a_live_runtime_wrapper() {
    let session_file = unique_session_file("live-runtime-saves");
    run_subtest_with_session_env(
        "settings_window_saves_only_in_a_live_runtime_subprocess",
        &session_file,
    );
}

#[gpui::test]
fn settings_window_saves_only_in_a_live_runtime_subprocess(cx: &mut gpui::TestAppContext) {
    if std::env::var_os(SESSION_SUBTEST_ENV).is_none() {
        return;
    }
    let session_file = PathBuf::from(
        std::env::var_os(SESSION_FILE_ENV).expect("the wrapper names the session file"),
    );
    let (store, events) = AppStore::new_test(std::sync::Arc::new(TestBackend));
    let (_main_view, cx) =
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

    let save_both = |target, cx: &mut gpui::VisualTestContext| {
        settings_window
            .update(cx, |settings, _window, cx| {
                settings.set_browser_open_target(target, cx);
                settings.persist_external_editor_preference(cx);
            })
            .expect("settings window should remain updatable");
        cx.run_until_parked();
    };

    save_both(crate::app::BrowserOpenTarget::NewWindow, cx);
    assert!(
        !session_file.exists(),
        "a test runtime must not write the session file"
    );

    crate::ui_runtime::with_override(crate::ui_runtime::UiRuntime::live(), || {
        save_both(crate::app::BrowserOpenTarget::ExistingWindow, cx);
    });
    assert_eq!(
        gitcomet_state::session::load_from_path(&session_file)
            .browser_open_target
            .as_deref(),
        Some(crate::app::BrowserOpenTarget::ExistingWindow.key())
    );
}

fn run_subtest_with_session_env(filter: &str, session_file: &Path) {
    let current_exe = std::env::current_exe().expect("locate current test binary");
    let output = Command::new(current_exe)
        .arg(filter)
        .arg("--nocapture")
        .env(SESSION_FILE_ENV, session_file)
        .env(SESSION_SUBTEST_ENV, "1")
        .output()
        .expect("spawn settings subtest process");
    assert!(
        output.status.success(),
        "subtest {filter} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

const SESSION_FILE_ENV: &str = "GITCOMET_SESSION_FILE";
const SESSION_SUBTEST_ENV: &str = "GITCOMET_SETTINGS_SESSION_SUBTEST";

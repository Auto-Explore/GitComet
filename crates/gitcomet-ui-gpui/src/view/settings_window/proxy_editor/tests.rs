use super::*;
use std::sync::Arc;

struct Host {
    editor: ProxyEditor,
}

impl ProxyHost for Host {
    fn proxy_editor(&mut self) -> &mut ProxyEditor {
        &mut self.editor
    }
}

impl gpui::Render for Host {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::from_percent(100).with_appearance(theme.metrics);
        self.editor.render(theme, scale, cx)
    }
}

fn repository() -> (
    tempfile::TempDir,
    RepositorySettings,
    RepositorySettingsTarget,
) {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let settings = RepositorySettings::shared(Arc::new(gitcomet_git_gix::GixBackend));
    let target = settings.lookup().resolve(dir.path()).unwrap();
    (dir, settings, target)
}

fn set_text(input: &Entity<components::TextInput>, text: &str, cx: &mut App) {
    input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
}

#[gpui::test]
fn a_repository_saves_its_rule_refuses_a_password_and_drops_stale_tests(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = repository();
    let key = target.key.clone();
    let window = cx.add_window(|_, cx| Host {
        editor: ProxyEditor::repository(settings.clone(), target, cx),
    });
    let mut cx = gpui::VisualTestContext::from_window(*window, cx);
    window
        .update(&mut cx, |host, _, cx| {
            let editor = &mut host.editor;
            assert_eq!(editor.mode, ProxyMode::Inherit);
            assert_eq!(editor.modes()[0], ProxyMode::Inherit);
            assert!(!editor.dirty(cx));
            editor.select_mode(ProxyMode::Custom, cx);
            set_text(&editor.url.clone(), "http://me:secret@proxy:8080", cx);
            editor.save(cx);
            assert_eq!(
                editor.error.as_deref(),
                Some(git_network::ProxyUrlError::Password.to_string().as_str())
            );
            assert_eq!(
                editor.test_disabled_reason(cx),
                Some("Fix the proxy URL to test it.")
            );
            editor.select_mode(ProxyMode::Direct, cx);
            assert_eq!(editor.error, None);
            editor.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(settings.proxy_rule(&key), Some(ProxyPolicy::Direct));
    window
        .update(&mut cx, |host, _, cx| {
            let editor = &mut host.editor;
            assert!(!editor.dirty(cx));
            assert!(matches!(&editor.status, Status::Done { ok: true, .. }));
            // An answer for settings the user has since edited is dropped.
            editor.status = Status::Testing;
            let stale = editor.generation;
            editor.select_mode(ProxyMode::Inherit, cx);
            editor.finish_test(stale, true, "late".into());
            assert_eq!(editor.status, Status::Idle);
            // The fixture has no HTTP remote, which the test reports.
            editor.test(cx);
            assert_eq!(editor.status, Status::Testing);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |host, _, _| {
            assert_eq!(
                host.editor.status,
                Status::Done {
                    ok: false,
                    text: "No HTTP or HTTPS remote to test".into()
                }
            );
        })
        .unwrap();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("proxy_inherited").is_some());
    assert!(cx.debug_bounds("proxy_url_input").is_none());
}

#[gpui::test]
fn the_global_proxy_applies_at_once_is_saved_and_can_test_the_proxy(cx: &mut gpui::TestAppContext) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let previous = git_network::global_proxy();
    let window = cx.add_window(|_, cx| Host {
        editor: ProxyEditor::global(cx),
    });
    let mut cx = gpui::VisualTestContext::from_window(*window, cx);
    window
        .update(&mut cx, |host, _, cx| {
            let editor = &mut host.editor;
            assert_eq!(
                editor.modes(),
                [ProxyMode::System, ProxyMode::Direct, ProxyMode::Custom]
            );
            editor.select_mode(ProxyMode::Direct, cx);
            assert_eq!(editor.test_disabled_reason(cx), Some(GLOBAL_TEST));
            editor.select_mode(ProxyMode::Custom, cx);
            set_text(&editor.url.clone(), &url, cx);
            set_text(&editor.bypass.clone(), "localhost", cx);
            editor.save(cx);
            let saved = ProxyPolicy::custom(&url, "localhost").unwrap();
            assert_eq!(git_network::global_proxy(), saved);
            assert_eq!(
                crate::view::preferences::patch::last_queued(cx).git_proxy,
                Some(saved)
            );
            git_network::install_global_proxy(previous);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |host, _, cx| {
            // Seeing the same text again, as on focus, keeps a running test.
            host.editor.test(cx);
            host.editor.url.update(cx, |_, cx| cx.notify());
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |host, _, _| match &host.editor.status {
            Status::Done { ok: true, text } => {
                assert!(
                    text.starts_with("Reached the proxy at 127.0.0.1:"),
                    "{text}"
                )
            }
            other => panic!("{other:?}"),
        })
        .unwrap();
}

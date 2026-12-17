use super::super::{
    SETTINGS_WINDOW_MIN_WIDTH_PX, SettingsWindowView, open_settings_window_to_workspace,
};
use super::*;
use crate::view::GitCometView;
use gitcomet_state::model::{AppState, Loadable};
use gitcomet_state::store::AppStore;
use gpui::size;
use std::ops::Deref;
use std::sync::Arc;

fn windows(cx: &App) -> Vec<gpui::WindowHandle<RepositoryWindow>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<RepositoryWindow>())
        .collect()
}

pub(super) fn fixture() -> (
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

#[gpui::test]
fn workspace_cogs_edit_a_closed_repository_while_settings_stays_open(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, _, target) = fixture();
    let missing = dir.path().join("missing");
    let (other, _, _) = fixture();
    let mut workspace = session::Workspace::new(vec![missing.clone(), target.workdir.clone()]);
    workspace.restore_on_launch = false;
    let id = workspace.id;
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(gitcomet_git_gix::GixBackend));
        repository_names::initialize(false, app);
        repository_names::request_missing(std::iter::once(&other.path().to_owned()), app);
        crate::workspaces::initialize_for_test(app, vec![workspace]);
        open_settings_window_to_workspace(app, id);
    });
    cx.run_until_parked();
    let handle = cx.update(|app| {
        app.windows()
            .into_iter()
            .find_map(|window| window.downcast::<SettingsWindowView>())
            .unwrap()
    });
    let mut settings = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    settings.simulate_resize(size(px(SETTINGS_WINDOW_MIN_WIDTH_PX), px(1400.)));
    settings.update(|window, app| {
        let _ = window.draw(app);
        let names = repository_names::RepositoryNames::snapshot(app);
        assert!(names.unavailable(&missing));
        assert!(names.target(other.path()).is_none());
        assert_eq!(names.target(dir.path()), Some(&target));
    });
    for (selector, expected) in [
        ("workspace_repository_settings_0", 0),
        ("workspace_repository_settings_1", 1),
    ] {
        let bounds = settings.debug_bounds(selector).unwrap();
        settings.simulate_click(bounds.center(), gpui::Modifiers::default());
        settings.run_until_parked();
        cx.update(|app| assert_eq!(windows(app).len(), expected));
    }
    let editor = cx.update(|app| windows(app)[0]);
    editor
        .update(cx, |view, _, cx| {
            assert_eq!(
                view.target,
                RepositorySettingsTarget {
                    workdir: crate::app::normalize_repository_open_path(target.workdir.clone()),
                    ..target.clone()
                }
            );
            view.input
                .update(cx, |input, cx| input.set_text("New name", cx));
            view.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| {
        assert_eq!(
            repository_names::RepositoryNames::snapshot(app)
                .alias(dir.path())
                .as_deref(),
            Some("New name")
        );
        assert!(
            repository_names::RepositoryNames::snapshot(app)
                .target(other.path())
                .is_some()
        );
        assert_eq!(app.windows().len(), 2);
        assert!(!crate::workspaces::is_open_in_a_window(app, id));
        assert_eq!(
            handle
                .read_with(app, |view, _| view.selected_workspace)
                .unwrap(),
            Some(id)
        );
    });
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&missing)
            .status()
            .unwrap()
            .success()
    );
    handle
        .update(cx, |view, _, cx| view.load_workspace_repositories(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| {
        let names = repository_names::RepositoryNames::snapshot(app);
        assert!(names.target(&missing).is_some());
        assert_eq!(names.alias(dir.path()).as_deref(), Some("New name"));
    });
}

pub(super) fn wait_for_active_checkout(
    store: &AppStore,
    mut advance: impl FnMut(),
) -> Arc<AppState> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let state = store.snapshot();
        if let Some(repo) = state
            .repos
            .iter()
            .find(|repo| Some(repo.id) == state.active_repo)
        {
            match &repo.open {
                Loadable::Ready(()) => return state,
                Loadable::Error(error) => panic!("Failed to open checkout: {error}"),
                Loadable::Loading | Loadable::NotLoaded => {}
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Checkout did not open"
        );
        advance();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[gpui::test]
fn closed_checkout_opens_only_on_the_explicit_git_flow_action(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    let backend = Arc::new(gitcomet_git_gix::GixBackend);
    let (store, events) = AppStore::new_test(backend.clone());
    store.disable_repo_monitors_for_test();
    let observer = store.clone();
    let (main, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, backend);
        let _ = window.draw(app);
        show(settings, target, None, app);
    });
    cx.run_until_parked();
    let handle = cx.update(|_, app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), &mut cx.cx);
    assert!(observer.snapshot().repos.is_empty());
    crate::view::test_support::redraw(&mut editor);
    let button = editor.debug_bounds("repository_git_flow_action").unwrap();
    editor.simulate_click(button.center(), gpui::Modifiers::default());
    editor.run_until_parked();
    let snapshot = wait_for_active_checkout(&observer, || cx.run_until_parked());
    assert_eq!(snapshot.repos.len(), 1);
    assert!(
        std::fs::canonicalize(&snapshot.repos[0].spec.workdir).unwrap()
            == dir.path().canonicalize().unwrap()
    );
    cx.update(|_, app| {
        assert!(!crate::view::test_support::popover_is_open(
            main.read(app),
            app
        ))
    });
}

#[gpui::test]
fn repository_windows_reuse_the_clone_and_guard_drafts(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    let linked_path = dir.path().join("linked");
    for args in [
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "fixture",
            "--allow-empty",
            "--no-gpg-sign",
        ],
        vec!["worktree", "add", "--detach", "-q", "linked"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
    }
    let linked = settings.lookup().resolve(&linked_path).unwrap();
    assert!(linked.linked);
    let (_other_dir, _, other) = fixture();
    cx.update(|app| {
        show(settings.clone(), target.clone(), None, app);
    });
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    handle
        .update(&mut editor, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("Draft", cx));
        })
        .unwrap();
    editor.run_until_parked();
    cx.update(|app| {
        show(settings.clone(), linked, None, app);
        assert_eq!(windows(app).len(), 1);
        show(settings, other, None, app);
        assert_eq!(windows(app).len(), 2);
        assert!(guard_quit(app));
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Keep editing");
    editor.run_until_parked();
    handle
        .update(&mut editor, |view, window, cx| {
            assert_eq!(view.input.read(cx).text(), "Draft");
            assert_eq!(view.target.workdir, target.workdir);
            assert!(view.dirty(cx));
            view.request_close(false, window, cx);
        })
        .unwrap();
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    cx.update(|app| assert_eq!(windows(app).len(), 1));
}

#[gpui::test]
fn temporarily_unavailable_checkout_keeps_the_draft_for_retry(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    cx.update(|app| show(settings.clone(), target, None, app));
    let handle = cx.update(|app| windows(app)[0]);
    let git = dir.path().join(".git");
    let parked = dir.path().join("parked");
    std::fs::rename(&git, &parked).unwrap();
    handle
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("Draft", cx));
            view.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        handle
            .read_with(cx, |view, cx| matches!(
                view.save_state,
                SaveState::Failed { .. }
            ) && view.dirty(cx))
            .unwrap()
    );
    std::fs::rename(parked, git).unwrap();
    handle.update(cx, |view, _, cx| view.save(cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(
        settings
            .lookup()
            .resolve(dir.path())
            .unwrap()
            .custom_name
            .as_deref(),
        Some("Draft")
    );
}

#[gpui::test]
fn narrow_repository_settings_reveal_the_full_name_and_path(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, mut target) = fixture();
    let name = "Comet ".repeat(20);
    target.custom_name = Some(name.trim().to_owned());
    target.workdir = target.workdir.join("a-very-long-worktree-folder".repeat(4));
    let path = crate::view::path_display::home_relative_display(&target.workdir);
    cx.update(|app| show(settings, target, None, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    crate::view::test_support::redraw(&mut editor);
    for (selector, expected) in [
        ("repository_settings_name", name.trim()),
        ("repository_settings_path", path.as_ref()),
    ] {
        let bounds = editor.debug_bounds(selector).unwrap();
        assert!(bounds.right() <= px(MIN_WIDTH));
        editor.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
        crate::view::tooltip::clear_visible_tooltip_text_for_test();
        crate::view::test_support::wait_for_native_tooltip(&mut editor);
        assert_eq!(
            crate::view::tooltip::tooltip_text_for_test().as_deref(),
            Some(expected)
        );
    }
}

#[gpui::test]
fn save_from_repository_window_updates_preferences_and_clears_draft(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    cx.update(|app| show(settings.clone(), target, None, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    editor.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    for (name, expected) in [("  Test name  ", Some("Test name")), ("   ", None)] {
        handle
            .update(&mut editor, |view, window, cx| {
                view.input.update(cx, |input, cx| input.set_text(name, cx));
                window.focus(&view.input.read(cx).focus_handle(), cx);
            })
            .unwrap();
        editor.run_until_parked();
        editor.update(|window, app| {
            let _ = window.draw(app);
        });
        let save = editor.debug_bounds("repository_name_save").unwrap();
        assert!(save.right() <= px(MIN_WIDTH) && save.bottom() <= px(MIN_HEIGHT));
        if expected.is_some() {
            editor.simulate_click(save.center(), gpui::Modifiers::default());
        } else {
            editor.simulate_keystrokes("enter");
        }
        editor.run_until_parked();
        assert!(
            handle
                .read_with(&editor, |view, cx| !view.dirty(cx)
                    && matches!(view.save_state, SaveState::Idle))
                .unwrap()
        );
        assert_eq!(
            settings
                .lookup()
                .resolve(dir.path())
                .unwrap()
                .custom_name
                .as_deref(),
            expected
        );
    }
}

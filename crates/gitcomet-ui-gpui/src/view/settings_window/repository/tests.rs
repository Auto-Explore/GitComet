use super::*;
use std::ops::Deref;

fn windows(cx: &App) -> Vec<gpui::WindowHandle<RepositoryWindow>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<RepositoryWindow>())
        .collect()
}

fn fixture() -> (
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
        show(settings.clone(), target.clone(), app);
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
        show(settings.clone(), linked, app);
        assert_eq!(windows(app).len(), 1);
        show(settings, other, app);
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
    cx.update(|app| show(settings.clone(), target, app));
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
fn save_from_repository_window_updates_preferences_and_clears_draft(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    cx.update(|app| show(settings.clone(), target, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    for (name, expected) in [("  Test name  ", Some("Test name")), ("   ", None)] {
        handle
            .update(&mut editor, |view, _, cx| {
                view.input.update(cx, |input, cx| input.set_text(name, cx));
                view.save(cx);
            })
            .unwrap();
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

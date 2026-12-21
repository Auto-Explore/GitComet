use super::super::{
    SETTINGS_WINDOW_MIN_HEIGHT_PX as MIN_HEIGHT, SETTINGS_WINDOW_MIN_WIDTH_PX as MIN_WIDTH,
    SettingsWindowView, open_settings_window_to_workspace,
};
use super::*;
use crate::view::test_support::{click_with, redraw};
use gitcomet_state::session;
use gpui::size;
use std::ops::Deref;
use std::sync::Arc;

mod git_flow;

fn show(settings: RepositorySettings, target: RepositorySettingsTarget, cx: &mut App) {
    show_section(settings, target, RepositorySection::General, cx)
}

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
fn returning_to_home_refreshes_closed_checkouts_after_a_drive_reconnects(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, settings, target) = fixture();
    settings
        .save_name(target.clone(), "Atlas".to_owned())
        .recv_blocking()
        .unwrap()
        .unwrap();
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(gitcomet_git_gix::GixBackend));
        repository_names::initialize(true, app);
    });
    let (store, events) =
        gitcomet_state::store::AppStore::new_test(Arc::new(crate::view::test_support::TestBackend));
    let (main, cx) = crate::view::GitCometView::open_test_window(cx, store, events);
    let home = cx.update(|_, app| main.read(app).home.clone());
    let refresh = |cx: &mut gpui::VisualTestContext| {
        home.update(cx, |home, cx| {
            home.set_active(false, cx);
            home.pinned_repos = vec![target.workdir.clone()];
            home.set_active(true, cx);
        });
        cx.run_until_parked();
        cx.update(|_, app| repository_names::RepositoryNames::snapshot(app))
    };
    let git = dir.path().join(".git");
    let parked = dir.path().join("parked");
    std::fs::rename(&git, &parked).unwrap();
    assert!(refresh(cx).unavailable(dir.path()));
    std::fs::rename(&parked, &git).unwrap();
    assert_eq!(refresh(cx).custom_name(dir.path()), Some("Atlas"));
    std::fs::rename(&git, &parked).unwrap();
    assert!(refresh(cx).unavailable(dir.path()));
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
        repository_names::refresh_names(std::iter::once(&other.path().to_owned()), app);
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
    settings.simulate_resize(size(px(MIN_WIDTH), px(1400.)));
    settings.update(|window, app| {
        let _ = window.draw(app);
        let names = repository_names::RepositoryNames::snapshot(app);
        assert!(names.unavailable(&missing));
        assert!(names.target(other.path()).is_none());
        assert_eq!(names.target(dir.path()), Some(&target));
    });
    let missing_row = settings.debug_bounds("workspace_repository_row_0").unwrap();
    let available_row = settings.debug_bounds("workspace_repository_row_1").unwrap();
    let action = settings
        .debug_bounds("settings_window_workspace_open")
        .unwrap();
    assert_eq!(available_row.size.height, action.size.height);
    assert_eq!(missing_row.bottom(), available_row.top());
    assert!(
        missing_row.size.height > available_row.size.height,
        "the warning gets its own line"
    );
    for id in [
        "workspace_repository_row_0",
        "workspace_repository_settings_0",
    ] {
        let reason = crate::kit::test_support::hover_tooltip(&mut settings, id).unwrap();
        assert!(reason.contains("could not be opened") && reason.contains("missing"));
    }
    assert_eq!(
        crate::kit::test_support::hover_tooltip(&mut settings, "workspace_repository_settings_1")
            .as_deref(),
        Some("Repository Settings")
    );
    let git = dir.path().join(".git");
    let parked = dir.path().join("parked");
    for (from, to, expected) in [
        (&git, &parked, "could not be opened"),
        (&parked, &git, "Repository Settings"),
    ] {
        std::fs::rename(from, to).unwrap();
        settings.update(|_, app| repository_names::request(std::iter::once(&target.workdir), app));
        settings.run_until_parked();
        crate::kit::tooltip::clear_visible_tooltip_text_for_test();
        redraw(&mut settings);
        let text = crate::kit::tooltip::tooltip_text_for_test();
        assert!(
            text.as_ref().is_some_and(|text| text.contains(expected)),
            "{expected}: {text:?}"
        );
    }
    for (selector, expected) in [
        ("workspace_repository_settings_0", 0),
        ("workspace_repository_row_0", 0),
        ("workspace_repository_row_1", 1),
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
            assert_eq!(view.target, target);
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
    let expected_title = |path: &Path| {
        format!(
            "Repository Settings — {}",
            path_display::path_display_string(path)
        )
    };
    cx.update(|app| show(settings.clone(), linked.clone(), app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    assert_eq!(editor.window_title(), Some(expected_title(&linked.workdir)));
    cx.update(|app| show(settings.clone(), target.clone(), app));
    assert_eq!(editor.window_title(), Some(expected_title(&target.workdir)));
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
    assert_eq!(editor.window_title(), Some(expected_title(&target.workdir)));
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
fn confirming_quit_protects_a_name_edited_after_the_terminal_prompt(cx: &mut gpui::TestAppContext) {
    use crate::view::close_deletes::{
        self, CloseDeletesAction, ClosePhase, DeleteRow, DeleteStatus,
    };
    use gitcomet_core::filesystem::{Operation, Request};
    let (_dir, settings, target) = fixture();
    cx.update(|app| show(settings, target, app));
    let editor = cx.update(|app| windows(app)[0]);
    let (store, events) =
        gitcomet_state::store::AppStore::new_test(Arc::new(crate::view::test_support::TestBackend));
    let (main, cx) = crate::view::GitCometView::open_test_window(cx, store, events);
    let prompt = cx.update(|_, app| {
        assert!(!guard_quit(app));
        main.update(app, |view, cx| {
            // The delete stage has already been approved for this quit.
            let rows = DeleteRow::for_request(&Request::new(Operation::Trash {
                sources: vec!["/tmp/file".into()],
            }));
            close_deletes::request(
                CloseDeletesAction::QuitApp,
                Some(rows),
                cx.weak_entity(),
                cx,
            );
            close_deletes::record(cx).unwrap().update(cx, |record, _| {
                record.rows[0].status = DeleteStatus::Stopped;
                record.phase = ClosePhase::Approved;
            });
            assert!(view.request_quit_or_warn(1, 1, Vec::new(), Vec::new(), cx));
            view.pending_terminal_shutdown_prompt.take().unwrap()
        })
    });
    editor
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("Draft", cx));
        })
        .unwrap();
    cx.update(|window, app| {
        main.update(app, |view, cx| {
            view.confirm_terminal_shutdown(prompt, window, cx)
        });
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Keep editing");
    cx.run_until_parked();
    assert!(
        cx.update(|_, app| close_deletes::record(app).is_none()),
        "Keep editing cancels the entire quit, including its previous approval"
    );
    editor
        .read_with(cx, |view, app| {
            assert_eq!(view.input.read(app).text(), "Draft")
        })
        .unwrap();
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
fn git_flow_is_a_searchable_repository_section_even_before_the_first_commit(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = fixture();
    cx.update(|app| {
        crate::app::bind_text_input_keys_for_test(app);
        show(settings, target, app);
    });
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.update(|window, _| window.activate());
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    redraw(&mut editor);
    assert!(
        editor
            .debug_bounds("settings_window_nav_git_flow")
            .is_some()
    );
    click_with(
        &mut editor,
        "repository_name_input",
        gpui::Modifiers::default(),
    );
    editor.simulate_keystrokes("d r a f t");
    click_with(
        &mut editor,
        "settings_window_nav_search",
        gpui::Modifiers::default(),
    );
    editor.simulate_keystrokes("g i t f l o w");
    editor.run_until_parked();
    redraw(&mut editor);
    assert!(editor.debug_bounds("settings_window_nav_general").is_none());
    assert!(editor.debug_bounds("repository_git_flow").is_some());
    assert!(editor.debug_bounds("git_flow_no_commits").is_some());
    assert!(editor.debug_bounds("git_flow_setup_submit").is_none());
    handle
        .read_with(cx, |view, app| {
            assert_eq!(view.input.read(app).text(), "draft");
        })
        .unwrap();
}

#[gpui::test]
fn repository_sidebar_search_filters_general_without_changing_the_draft(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = fixture();
    cx.update(|app| {
        crate::app::bind_text_input_keys_for_test(app);
        show(settings, target, app);
    });
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.update(|window, _| window.activate());
    editor.simulate_resize(super::super::settings_window_default_size_for_percent(100));
    redraw(&mut editor);
    let nav = editor.debug_bounds("settings_window_nav").unwrap();
    let search = editor.debug_bounds("settings_window_nav_search").unwrap();
    let general = editor.debug_bounds("settings_window_nav_general").unwrap();
    let content = editor.debug_bounds("settings_window_content_pane").unwrap();
    assert!(search.bottom() <= general.top());
    assert!(nav.right() <= content.left());
    assert!(
        editor
            .debug_bounds("settings_window_nav_workspaces")
            .is_none()
    );
    assert!(
        editor
            .debug_bounds("settings_window_nav_appearance")
            .is_none()
    );
    click_with(
        &mut editor,
        "repository_name_input",
        gpui::Modifiers::default(),
    );
    editor.simulate_keystrokes("d r a f t");
    click_with(
        &mut editor,
        "settings_window_nav_search",
        gpui::Modifiers::default(),
    );
    editor.simulate_keystrokes("n a m e");
    handle
        .read_with(cx, |view, app| {
            assert_eq!(view.input.read(app).text(), "draft");
            assert_eq!(view.search_input.read(app).text(), "name");
        })
        .unwrap();
    editor.run_until_parked();
    redraw(&mut editor);
    assert!(editor.debug_bounds("settings_window_nav_general").is_some());
    editor.simulate_keystrokes("z");
    editor.run_until_parked();
    redraw(&mut editor);
    assert!(editor.debug_bounds("settings_window_nav_general").is_none());
    assert!(editor.debug_bounds("settings_window_nav_empty").is_some());
    editor.simulate_keystrokes("backspace");
    editor.run_until_parked();
    redraw(&mut editor);
    assert!(editor.debug_bounds("settings_window_nav_general").is_some());
    assert!(editor.debug_bounds("settings_window_nav_empty").is_none());
    assert!(editor.debug_bounds("repository_name_save").is_some());
    handle
        .read_with(cx, |view, app| {
            assert_eq!(view.input.read(app).text(), "draft");
        })
        .unwrap();
}

#[gpui::test]
fn live_zoom_grows_a_narrow_repository_window_to_fit_the_sidebar(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = fixture();
    cx.update(|app| show(settings, target, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    cx.update(|app| crate::app::set_window_ui_scale_percent(app, handle.window_id(), Some(200)));
    editor.run_until_parked();
    let expected = super::super::settings_window_min_size_for_percent(200);
    editor.update(|window, _| {
        assert_eq!(window.rem_size(), ui_scale::rem_size_for_percent(200));
        assert_eq!(window.bounds().size, expected);
    });
    editor.simulate_resize(expected);
    redraw(&mut editor);
    let nav = editor.debug_bounds("settings_window_nav").unwrap();
    let input = editor.debug_bounds("repository_name_input").unwrap();
    let save = editor.debug_bounds("repository_name_save").unwrap();
    assert!(input.left() >= nav.right() && input.size.width > px(100.));
    assert!(input.right() <= save.left() && save.right() <= expected.width);
}

#[gpui::test]
fn narrow_repository_settings_reveal_the_full_name_and_path(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, mut target) = fixture();
    let name = "Comet ".repeat(20);
    target.custom_name = Some(name.trim().to_owned());
    target.workdir = target.workdir.join("a-very-long-worktree-folder".repeat(4));
    let path = crate::view::path_display::home_relative_display(&target.workdir);
    cx.update(|app| show(settings, target, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    redraw(&mut editor);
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
fn repository_settings_confirm_copies_in_the_name_field(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = fixture();
    cx.update(|app| show(settings, target, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    handle
        .update(&mut editor, |view, window, cx| {
            view.input.update(cx, |input, cx| {
                input.set_text("Project", cx);
                input.select_all_text(window, cx);
            });
            window.focus(&view.input.read(cx).focus_handle(), cx);
        })
        .unwrap();
    editor.run_until_parked();
    editor.simulate_keystrokes("secondary-c");
    editor.run_until_parked();
    assert_eq!(
        editor
            .read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("Project")
    );
    assert!(editor.debug_bounds("toast_close_1").is_some());
}

#[gpui::test]
fn save_from_repository_window_updates_preferences_and_clears_draft(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = fixture();
    cx.update(|app| show(settings.clone(), target, app));
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    editor.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    assert_eq!(
        crate::kit::test_support::hover_tooltip(&mut editor, "repository_name_save").as_deref(),
        Some("The repository name has not changed.")
    );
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

#[gpui::test]
fn a_repository_inside_wsl_chooses_its_linux_git_and_others_do_not_offer_it(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, ordinary) = fixture();
    let workdir = PathBuf::from(r"\\wsl.localhost\Ubuntu-Test\home\me\wsl-git-field");
    let location = gitcomet_core::wsl::wsl_location(&workdir).unwrap();
    let target = RepositorySettingsTarget {
        key: gitcomet_state::model::RepositoryKey::Worktree(workdir.clone()),
        workdir: workdir.clone(),
        linked: false,
        custom_name: None,
    };
    cx.update(|app| show(settings.clone(), ordinary, app));
    let plain = cx.update(|app| windows(app)[0]);
    let mut plain_cx = gpui::VisualTestContext::from_window(*plain.deref(), cx);
    redraw(&mut plain_cx);
    assert!(plain_cx.debug_bounds("repository_wsl_git_input").is_none());
    assert!(plain_cx.debug_bounds("repository_wsl_agent").is_none());

    cx.update(|app| show(settings, target, app));
    let handle = cx.update(|app| {
        windows(app)
            .into_iter()
            .find(|window| *window != plain)
            .unwrap()
    });
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    redraw(&mut editor);
    assert!(editor.debug_bounds("repository_wsl_git_input").is_some());
    if gitcomet_core::agent::bundled() && std::env::var_os("GITCOMET_WSL_AGENT").is_none() {
        for enabled in [true, false] {
            click_with(&mut editor, "repository_wsl_agent", gpui::Modifiers::none());
            editor.run_until_parked();
            redraw(&mut editor);
            assert_eq!(gitcomet_core::agent::enabled(&location.distro), enabled);
        }
    }
    handle
        .update(&mut editor, |view, _, cx| {
            assert!(!view.dirty(cx));
            let field = view.wsl_git.as_ref().unwrap();
            field
                .input
                .update(cx, |input, cx| input.set_text("/opt/git/bin/git", cx));
        })
        .unwrap();
    editor.run_until_parked();
    redraw(&mut editor);
    handle
        .update(&mut editor, |view, _, cx| assert!(view.dirty(cx)))
        .unwrap();
    click_with(
        &mut editor,
        "repository_wsl_git_save",
        gpui::Modifiers::none(),
    );
    editor.run_until_parked();
    assert_eq!(
        gitcomet_core::wsl::git_program(&location),
        "/opt/git/bin/git"
    );
    handle
        .update(&mut editor, |view, _, cx| {
            assert!(!view.dirty(cx));
            view.wsl_git
                .as_ref()
                .unwrap()
                .input
                .update(cx, |input, cx| input.set_text("", cx));
            view.save_wsl_git(cx);
        })
        .unwrap();
    assert_eq!(gitcomet_core::wsl::git_program(&location), "git");
}

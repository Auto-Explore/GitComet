use super::*;
use crate::view::review_navigation::ReviewNavigation;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, Diff, FileDiffText, FileStatusKind};

fn prepare_files(fixture: &NavigationFixture, cx: &mut gpui::VisualTestContext) {
    let mut state = (*fixture.store.snapshot()).clone();
    let repo = &mut state.repos[0];
    let id = fixture.commits[0].id.clone();
    let target = DiffTarget::commit(id.clone(), "a.rs".into());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id,
        message: "edit files".into(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: String::new(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files: ["a.rs", "b.rs"]
            .map(|path| CommitFileChange::new(path.into(), FileStatusKind::Modified))
            .to_vec(),
    }));
    repo.history_state.commit_details_rev += 1;
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff = Loadable::Ready(Arc::new(Diff::from_unified(
        target,
        "--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old one\n+new one\n@@ -10 +10 @@\n-old two\n+new two\n",
    )));
    let old_text = "old one\n2\n3\n4\n5\n6\n7\n8\n9\nold two\n";
    repo.diff_state.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new(
        "a.rs".into(),
        Some(old_text.into()),
        Some(old_text.replace("old", "new")),
    ))));
    repo.diff_state.diff_file_rev += 1;
    repo.diff_state.diff_state_rev += 1;
    repo.diff_state.diff_rev += 1;
    let state = Arc::new(state);
    fixture.store.replace_snapshot_for_test(state.clone());
    set_history_view_state_for_tests(cx, &fixture.root, state);
    cx.update(|_, app| {
        fixture.root.update(app, |view, cx| {
            view.set_diff_content_mode(DiffContentMode::Collapsed, cx);
        });
    });
}

fn open_files(
    fixture: &NavigationFixture,
    cx: &mut gpui::VisualTestContext,
) -> gpui::VisualTestContext {
    prepare_files(fixture, cx);
    fixture.place_diff(cx, DiffPlacement::ExternalWindow);
    drawn(fixture.external_window(cx).expect("detached diff"), cx)
}

#[gpui::test]
fn detached_diff_menu_gets_the_click_over_a_recent_copy_notice(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_files(&fixture, cx);
    let stream = |app: &gpui::App| {
        fixture
            .root
            .read(app)
            .ui_model
            .read(app)
            .preferences
            .diff
            .stream
    };
    let before = external.update(|_, app| stream(app));
    crate::view::test_support::assert_diff_menu_over_copy_notice(
        &mut external,
        &fixture.diff,
        "context_menu_scroll_through_all_files",
    );
    assert_ne!(before, external.update(|_, app| stream(app)));
}

#[gpui::test]
fn a_detached_hunk_menu_cannot_follow_the_selection_to_another_file(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let select = |cx: &mut gpui::VisualTestContext, file: &str| {
        let mut state = (*fixture.store.snapshot()).clone();
        let diff = &mut state.repos[0].diff_state;
        let target =
            DiffTarget::working_tree(file.into(), gitcomet_core::domain::DiffArea::Unstaged);
        diff.diff_target = Some(target.clone());
        diff.diff_target_rev += 1;
        diff.diff = Loadable::Ready(Arc::new(Diff::from_unified(
            target,
            &format!(
                "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-old\n+new\n"
            ),
        )));
        diff.diff_rev += 1;
        diff.diff_state_rev += 1;
        let state = Arc::new(state);
        fixture.store.replace_snapshot_for_test(state.clone());
        set_history_view_state_for_tests(cx, &fixture.root, state);
    };
    select(cx, "a.rs");
    fixture.place_diff(cx, DiffPlacement::ExternalWindow);
    let window = fixture.external_window(cx).unwrap();
    let mut external = drawn(window, cx);
    external.update(|window, app| {
        fixture.diff.update(app, |pane, cx| {
            pane.open_diff_hunk_menu_at(3, gpui::point(px(100.), px(100.)), window, cx);
        });
    });
    let mut external = drawn(window, cx);
    assert!(external.debug_bounds("context_menu_discard_hunk").is_some());
    select(cx, "b.rs");
    assert_eq!(fixture.external_window(cx), Some(window));
    let mut external = drawn(window, cx);
    assert!(!external.update(|window, app| GitCometView::external_diff_menu_open(window, app)));
    assert!(external.debug_bounds("context_menu_discard_hunk").is_none());
}

#[gpui::test]
fn deactivating_a_detached_diff_dismisses_its_context_menu(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    fixture.navigate(cx, ReviewNavigation::Diff);
    let mut external = drawn(handle, cx);
    let position = external.debug_bounds("diff_placement").unwrap().center();
    external.simulate_click(position, gpui::Modifiers::default());
    external.run_until_parked();
    assert!(external.update(|window, app| GitCometView::external_diff_menu_open(window, app)));
    external.deactivate_window();
    external.run_until_parked();
    assert!(!external.update(|window, app| GitCometView::external_diff_menu_open(window, app)));
    assert_eq!(fixture.external_window(cx), Some(handle));
}

#[gpui::test]
fn file_keys_only_move_the_diff_in_their_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_files(&fixture, cx);
    let commit = &fixture.commits[0].id;
    let target = |path: &str| Some(DiffTarget::commit(commit.clone(), path.into()));

    fixture.focus_stop(cx, MainStop::History);
    cx.simulate_keystrokes("f4");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(fixture.shown_diff(), target("a.rs"));

    external.simulate_keystrokes("f4");
    wait_for_store(cx, &fixture.root, "next file in detached window", || {
        fixture.shown_diff() == target("b.rs")
    });
    external.simulate_keystrokes("f1");
    wait_for_store(
        cx,
        &fixture.root,
        "previous file in detached window",
        || fixture.shown_diff() == target("a.rs"),
    );
}

#[gpui::test]
fn change_and_search_keys_use_their_own_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_files(&fixture, cx);
    let diff = &fixture.diff;
    wait_until(
        &mut external,
        "the detached diff's two rendered change blocks",
        |external| {
            external.update(|window, app| {
                let _ = window.draw(app);
                diff.read(app).diff_nav_entries().len() == 2
            })
        },
    );
    let anchor =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, app| diff.read(app).diff_selection_anchor);
    let changes = external.update(|_, app| diff.read(app).diff_nav_entries());
    let [first, second]: [usize; 2] = changes
        .as_ref()
        .try_into()
        .expect("two visible change blocks");

    external.simulate_keystrokes("f3 f2");
    assert_eq!(anchor(&mut external), Some(first));
    external.update(|window, app| {
        crate::app::install_global_diff_navigation_actions_for_test(app);
        window.blur(app);
    });
    external.simulate_keystrokes("f7");
    assert_eq!(anchor(&mut external), Some(second));
    external.simulate_keystrokes("f2");
    assert_eq!(anchor(&mut external), Some(first));
    fixture.focus_stop(cx, MainStop::History);
    cx.simulate_keystrokes("f7 f3");
    assert_eq!(anchor(cx), Some(first));
    external.simulate_keystrokes("f3");
    assert_eq!(anchor(&mut external), Some(second));

    let placement = external.debug_bounds("diff_placement").unwrap().center();
    external.simulate_click(placement, gpui::Modifiers::default());
    external = drawn(external.update(|window, _| window.window_handle()), cx);
    assert!(external.debug_bounds("context_menu_split_below").is_some());
    let menu_focus = external.update(|window, app| window.focused(app).unwrap());
    external.simulate_keystrokes("f6 shift-f7");
    assert!(external.update(|window, _| menu_focus.is_focused(window)));
    assert_eq!(anchor(&mut external), Some(second));
    external.simulate_keystrokes("escape");
    cx.update(|window, app| {
        crate::app::set_diff_fallback_enabled(window.window_handle().window_id(), false, app);
    });
    external.update(|window, app| {
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        window.blur(app);
    });
    external.simulate_keystrokes("secondary-f");
    external.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(external.debug_bounds("diff_search_overlay").is_some());
    assert!(!cx.update(|_, app| fixture.history.read(app).history_find_is_open()));
    cx.simulate_keystrokes("secondary-f");
    assert!(cx.update(|_, app| fixture.history.read(app).history_find_is_open()));
}

#[gpui::test]
fn commit_shortcuts_in_the_diff_step_the_owners_history(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_files(&fixture, cx);
    cx.simulate_keystrokes("secondary-p");
    assert!(cx.update(|_, app| fixture.root.read(app).command_palette_open));
    external.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 1);
    external.simulate_keystrokes("alt-shift-up");
    fixture.assert_commit(cx, 0);
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);

    external.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(
            app,
            Arc::new(crate::view::test_support::TestBackend),
        );
        window.blur(app);
    });
    external.simulate_keystrokes("alt-shift-down");
    fixture.assert_commit(cx, 1);
}

#[gpui::test]
fn keyboard_focus_returns_with_reattached_diff(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    assert_eq!(fixture.focused_stop(cx), MainStop::History);

    fixture.navigate(cx, ReviewNavigation::Diff);
    let mut external = drawn(handle, cx);
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(handle));

    fixture.place_diff(cx, DiffPlacement::SplitBelow);
    assert_eq!(fixture.external_window(cx), None);
    assert_eq!(fixture.focused_stop(cx), MainStop::Diff);
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        Some(cx.update(|window, _| window.window_handle()))
    );
}

#[gpui::test]
fn closing_the_active_diff_returns_the_keyboard_to_history(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    fixture.navigate(cx, ReviewNavigation::Diff);
    let mut external = drawn(handle, cx);
    external.simulate_close();
    external.deactivate_window();
    external.update(|window, _| window.remove_window());
    fixture.wait_for_closed_diff(cx, "native close of active diff");
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        Some(cx.update(|window, _| window.window_handle()))
    );
}

/// The title bar's close closes the diff as the window's own close does,
/// and the keyboard goes back to History in the main window.
#[gpui::test]
fn the_title_bar_close_closes_the_diff(cx: &mut gpui::TestAppContext) {
    if cfg!(target_os = "macos") {
        return;
    }
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let handle = fixture.open_external(cx, 0);
    fixture.navigate(cx, ReviewNavigation::Diff);
    let mut external = drawn(handle, cx);
    let close = external
        .debug_bounds("titlebar_win_close")
        .expect("a close control");
    external.simulate_click(close.center(), gpui::Modifiers::default());
    fixture.wait_for_closed_diff(cx, "the title bar's close");
    assert_eq!(fixture.focused_stop(cx), MainStop::History);
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        Some(cx.update(|window, _| window.window_handle()))
    );
}

/// Escape in the diff's window closes its search first. Otherwise it brings
/// the main window forward with the keyboard on the changed files, from
/// wherever the keyboard was in the diff's window, and leaves the diff and
/// its window open. `Enter`'s step, to the diff, crosses back.
#[gpui::test]
fn escape_in_the_diff_window_returns_the_keyboard_to_the_files(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let _ = open_files(&fixture, cx);
    let window = fixture.external_window(cx).expect("detached diff");
    let main = cx.update(|window, _| window.window_handle());
    let active = |cx: &mut gpui::VisualTestContext| cx.cx.update(|app| app.active_window());
    let files_focused = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            fixture
                .root
                .read(app)
                .details_pane
                .read(app)
                .review_file_focus(crate::view::rows::FileListId::CommitFiles)
                .is_focused(window)
        })
    };
    // A close would reach the store on its own thread: give it the time.
    let back_on_the_files = |cx: &mut gpui::VisualTestContext, what: &str| {
        for _ in 0..20 {
            sync_view_with_store(cx, &fixture.root);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fixture.external_window(cx), Some(window), "{what}");
        assert!(fixture.shown_diff().is_some(), "{what}: the diff stays");
        assert_eq!(
            active(cx),
            Some(main),
            "{what}: the main window comes forward"
        );
        assert!(files_focused(cx), "{what}: the keyboard is on the files");
    };
    let into_the_diff = |cx: &mut gpui::VisualTestContext| {
        fixture.navigate(cx, ReviewNavigation::Diff);
        let mut external = drawn(window, cx);
        assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);
        assert_eq!(active(cx), Some(window));
        external
    };

    let mut external = into_the_diff(cx);
    external.simulate_keystrokes("escape");
    back_on_the_files(cx, "Escape on the diff");

    let mut external = into_the_diff(cx);
    external.simulate_keystrokes("secondary-f");
    let mut external = drawn(window, cx);
    assert!(external.debug_bounds("diff_search_overlay").is_some());
    external.simulate_keystrokes("escape");
    let mut external = drawn(window, cx);
    assert!(
        external.debug_bounds("diff_search_overlay").is_none(),
        "Escape closes the search"
    );
    assert_eq!(
        active(cx),
        Some(window),
        "and leaves the keyboard in the diff"
    );
    external.simulate_keystrokes("escape");
    back_on_the_files(cx, "Escape after the search closed");

    let mut external = into_the_diff(cx);
    external.update(|window, app| {
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        window.blur(app);
    });
    external.simulate_keystrokes("escape");
    back_on_the_files(cx, "Escape with nothing focused");
}

/// A commit's diffs read with the keyboard alone, across both windows:
/// History, its files, the diff in its own window, and back to History for
/// the next commit, with the diff's window open throughout.
#[gpui::test]
fn the_keyboard_alone_walks_history_files_and_the_diff_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let _ = open_files(&fixture, cx);
    let window = fixture.external_window(cx).expect("detached diff");
    let main = cx.update(|window, _| window.window_handle());
    let active = |cx: &mut gpui::VisualTestContext| cx.cx.update(|app| app.active_window());
    let files_focused = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            fixture
                .root
                .read(app)
                .details_pane
                .read(app)
                .review_file_focus(crate::view::rows::FileListId::CommitFiles)
                .is_focused(window)
        })
    };

    fixture.focus_stop(cx, MainStop::History);
    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    assert!(files_focused(cx), "Enter in History: to the files");

    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    let mut external = drawn(window, cx);
    assert_eq!(
        active(cx),
        Some(window),
        "Enter on a file: to the diff's window"
    );
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);

    external.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        active(cx),
        Some(main),
        "Escape in the diff: back to the main window"
    );
    assert!(files_focused(cx), "at the files");

    cx.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        fixture.focused_stop(cx),
        MainStop::History,
        "Escape again: History"
    );
    cx.simulate_keystrokes("down");
    sync_view_with_store(cx, &fixture.root);
    fixture.assert_commit(cx, 1);
    assert_eq!(
        fixture.external_window(cx),
        Some(window),
        "the diff's window stays"
    );
    assert!(fixture.shown_diff().is_some(), "and its diff");
}

fn open_preview(
    fixture: &NavigationFixture,
    cx: &mut gpui::VisualTestContext,
) -> gpui::VisualTestContext {
    fixture.place_diff(cx, DiffPlacement::SplitBelow);
    prepare_files(fixture, cx);
    cx.update(|window, _| window.activate());
    fixture.focus_stop(cx, MainStop::History);
    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    fixture.place_diff(cx, DiffPlacement::ExternalWindow);
    drawn(fixture.external_window(cx).expect("preview"), cx)
}

#[gpui::test]
fn a_new_preview_returns_unsolicited_focus_to_the_files(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_preview(&fixture, cx);
    let main = cx.update(|window, _| window.window_handle());
    external.update(|window, _| window.activate());
    external.run_until_parked();
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(main));
    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        fixture.external_window(cx)
    );
}

#[gpui::test]
fn entering_a_new_preview_explicitly_keeps_focus_there(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_preview(&fixture, cx);
    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        fixture.external_window(cx)
    );
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);
}

#[gpui::test]
fn clicking_the_preview_keeps_the_keyboard_in_its_menu(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let mut external = open_preview(&fixture, cx);
    let position = external.debug_bounds("diff_placement").unwrap().center();
    external.simulate_click(position, gpui::Modifiers::default());
    external.update(|window, _| window.activate());
    external.run_until_parked();
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        fixture.external_window(cx)
    );
    assert!(external.update(|window, app| GitCometView::external_diff_menu_open(window, app)));
}

#[cfg(target_os = "linux")]
fn watch_file_preview(
    fixture: &NavigationFixture,
    cx: &mut gpui::VisualTestContext,
) -> (gpui::VisualTestContext, crate::view::wslg::MockHost) {
    let requests = cx.update(|_, app| crate::view::wslg::MockHost::install(app));
    (open_preview(fixture, cx), requests)
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn wslg_does_not_reverse_a_late_activation(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let (mut external, requests) = watch_file_preview(&fixture, cx);
    let diff = fixture.external_window(cx).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    external.update(|window, _| window.activate());
    external.run_until_parked();
    assert!(requests.next_focus().is_none());
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(diff));
}

/// WSLg can put a file preview in front of the file list even when the
/// window was opened unfocused. Return only that unsolicited activation.
#[cfg(target_os = "linux")]
#[gpui::test]
fn wslg_preview_keeps_the_file_list_until_enter(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let (mut external, requests) = watch_file_preview(&fixture, cx);
    let diff = fixture.external_window(cx).unwrap();
    let main = cx.update(|window, _| window.window_handle());

    external.update(|window, _| window.activate());
    external.run_until_parked();
    let (target, preview) = requests.next_focus().expect("preview returns to the list");
    assert_eq!(target, main);
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(main));

    cx.simulate_keystrokes("enter");
    sync_view_with_store(cx, &fixture.root);
    let (target, enter) = requests.next_focus().expect("Enter goes to the diff");
    assert_eq!(target, diff);
    assert_ne!(preview, enter, "a late preview cannot override Enter");
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(diff));
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);
    external.simulate_keystrokes("secondary-f escape");
    external.run_until_parked();
    let input = external.update(|_, cx| crate::view::review_navigation::input_serial(cx));
    assert_ne!(input, enter, "search cancels any in-flight handoff");
    assert!(
        requests.next_focus().is_none(),
        "search consumes the first Escape"
    );
    external.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        requests.next_focus().unwrap().0,
        main,
        "Escape returns to the list"
    );
    assert_eq!(fixture.external_window(cx), Some(diff));
    external.update(|window, _| window.activate());
    external.run_until_parked();
    assert!(
        requests.next_focus().is_none(),
        "a later activation stays in the diff"
    );
}

/// Escape typed in the diff's window takes the keyboard to the files even
/// when the main window's terminal had it last. An open command palette
/// there keeps the main window back: the diff's window stays in front.
#[gpui::test]
fn escape_in_the_diff_window_passes_a_terminal_but_not_the_palette(cx: &mut gpui::TestAppContext) {
    use crate::view::mod_helpers::{RepoTerminalSession, TerminalInstance};
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let _ = open_files(&fixture, cx);
    let window = fixture.external_window(cx).expect("detached diff");
    let main = cx.update(|window, _| window.window_handle());
    let active = |cx: &mut gpui::VisualTestContext| cx.cx.update(|app| app.active_window());
    let files_focused = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            fixture
                .root
                .read(app)
                .details_pane
                .read(app)
                .review_file_focus(crate::view::rows::FileListId::CommitFiles)
                .is_focused(window)
        })
    };
    let terminal_focused = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            fixture
                .root
                .read(app)
                .focused_terminal_viewport(window, app)
                .is_some()
        })
    };
    let into_the_diff = |cx: &mut gpui::VisualTestContext| {
        let mut external = drawn(window, cx);
        external.update(|window, app| {
            let focus = fixture.diff.read(app).diff_panel_focus_handle.clone();
            window.focus(&focus, app);
            window.activate();
        });
        external.run_until_parked();
        assert_eq!(active(cx), Some(window));
        external
    };
    cx.update(|window, app| {
        fixture.root.update(app, |root, cx| {
            let focus = cx.focus_handle();
            let viewport_focus = focus.clone();
            let viewport = cx.new(move |cx| {
                gitcomet_ui_terminal::TerminalViewportView::with_backend(
                    viewport_focus,
                    None,
                    None,
                    cx,
                )
            });
            let instance = TerminalInstance {
                focus_handle: focus.clone(),
                pty_sender: None,
                child_pid: None,
                events_rx: None,
                connected: true,
                viewport,
                session_seq: 1,
                title: "terminal".into(),
                pending_input: None,
            };
            root.terminal_sessions.insert(
                RepoId(1),
                RepoTerminalSession {
                    workdir: PathBuf::from("/repository"),
                    repo_name: "repository".into(),
                    instances: vec![instance],
                    active_index: 0,
                },
            );
            root.active_bottom_panel.insert(
                RepoId(1),
                crate::view::mod_helpers::BottomPanelTab::Terminal,
            );
            window.focus(&focus, cx);
            cx.notify();
        });
    });
    sync_view_with_store(cx, &fixture.root);

    assert!(
        terminal_focused(cx),
        "the main window's keyboard is in its terminal"
    );

    // Losing the keyboard to the diff's window clears the main window's focus,
    // terminal and all, so the terminal never stands in Escape's way.
    let mut external = into_the_diff(cx);
    sync_view_with_store(cx, &fixture.root);
    assert!(cx.update(|window, app| window.focused(app).is_none()));
    external.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(active(cx), Some(main), "the main window comes forward");
    assert!(files_focused(cx), "with the keyboard on the files");
    assert!(!terminal_focused(cx), "not in the terminal");

    cx.update(|_, app| {
        fixture
            .root
            .update(app, |root, _| root.command_palette_open = true)
    });
    let mut external = into_the_diff(cx);
    external.simulate_keystrokes("escape");
    sync_view_with_store(cx, &fixture.root);
    assert_eq!(
        active(cx),
        Some(window),
        "the palette keeps the main window"
    );
    assert_eq!(fixture.focused_stop(&mut external), MainStop::Diff);
}

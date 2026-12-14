use super::*;
use crate::view::review_navigation::ReviewNavigation;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, Diff, FileDiffText, FileStatusKind};

fn open_files(
    fixture: &NavigationFixture,
    cx: &mut gpui::VisualTestContext,
) -> gpui::VisualTestContext {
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
    fixture.place_diff(cx, DiffPlacement::ExternalWindow);
    drawn(fixture.external_window(cx).expect("detached diff"), cx)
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
    let [first, second]: [usize; 2] = changes.try_into().expect("two visible change blocks");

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

/// Escape closes the diff window's search, but never the window or its
/// diff, wherever the keyboard is in it.
#[gpui::test]
fn escape_never_closes_the_window(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = mount_navigation(cx, false, 6);
    let window = fixture.open_external(cx, 0);
    // A close would reach the store on its own thread: give it the time.
    let still_open = |cx: &mut gpui::VisualTestContext, what: &str| {
        for _ in 0..20 {
            sync_view_with_store(cx, &fixture.root);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fixture.external_window(cx), Some(window), "{what}");
        assert!(fixture.shown_diff().is_some(), "{what}: the diff stays");
    };
    let mut external = drawn(window, cx);
    external.update(|window, app| {
        let focus = fixture.diff.read(app).diff_panel_focus_handle.clone();
        window.focus(&focus, app);
    });
    external.simulate_keystrokes("escape");
    still_open(cx, "Escape on the diff");

    external.simulate_keystrokes("secondary-f");
    let mut external = drawn(window, cx);
    assert!(external.debug_bounds("diff_search_overlay").is_some());
    external.simulate_keystrokes("escape");
    let mut external = drawn(window, cx);
    assert!(
        external.debug_bounds("diff_search_overlay").is_none(),
        "Escape closes the search"
    );
    external.simulate_keystrokes("escape");
    still_open(cx, "Escape after the search closed");

    external.update(|window, app| {
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        window.blur(app);
    });
    external.simulate_keystrokes("escape");
    still_open(cx, "Escape with nothing focused");
}

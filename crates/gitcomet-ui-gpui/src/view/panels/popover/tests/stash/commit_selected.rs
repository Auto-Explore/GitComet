//! Selected mode: the commit button opens the stash checklist as a commit,
//! with the staged changes ticked, and commits only what is ticked.

use super::*;
use crate::view::panels::layout::{CommitMode, CommitModeSetting};

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

#[gpui::test]
fn the_commit_checklist_starts_with_staged_changes_and_commits_only_the_ticks(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, _) = stash_store();
    let root = dir.path();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        gitcomet_ui_kit::globals::set(app, CommitModeSetting(CommitMode::Selected));
        let pane = view.read(app).details_pane.clone();
        pane.update(app, |pane, cx| {
            pane.commit_message_editor
                .update(cx, |editor, cx| editor.set_text("picked", cx));
        });
        let _ = window.draw(app);
    });
    refresh_and_draw(cx);
    click_debug_selector(cx, "commit_button");
    wait_for_stash_control(cx, "stash_check_1");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_message_input.read(app).text(), "picked");
        assert_eq!(
            host.stash_area_state("a.txt", DiffArea::Staged),
            CheckState::Checked
        );
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
    });

    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    // A real `git commit` runs in the background; under a loaded test run it
    // can take longer than the shared three-second wait, so allow ~30 s.
    let mut attempts = 0;
    while text(git(root, &["log", "-1", "--format=%s"])).trim() != "picked" {
        attempts += 1;
        assert!(attempts < 1500, "timed out waiting for the selected commit");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(text(git(root, &["show", "HEAD:a.txt"])), "base\nstaged\n");
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "base\nstaged\none\ntwo\n"
    );
    assert_eq!(text(git(root, &["diff", "--cached", "--name-only"])), "");
    assert_eq!(
        text(git(root, &["status", "--porcelain"])),
        " M a.txt\n?? new.txt\n"
    );
}

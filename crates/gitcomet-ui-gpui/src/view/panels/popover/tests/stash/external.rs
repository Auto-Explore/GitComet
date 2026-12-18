use super::super::drain_and_sync_store;
use super::{
    CheckState, GitCometView, Msg, RepoId, StashSeed, click_debug_selector, git, open_named_stash,
    refresh_and_draw, stash_store, wait_for_stash_close, wait_for_stash_control, wait_until,
};
use gitcomet_state::msg::RepoExternalChange;
use gpui::{Entity, VisualTestContext};
use std::fs;

fn report_change(
    view: &Entity<GitCometView>,
    cx: &mut VisualTestContext,
    repo_id: RepoId,
    change: RepoExternalChange,
) {
    cx.update(|_, app| {
        view.read(app)
            .store
            .dispatch(Msg::RepoExternallyChanged { repo_id, change });
    });
    drain_and_sync_store(view, cx);
}

fn wait_for_review(cx: &mut VisualTestContext) {
    wait_until("up-to-date stash draft", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.debug_bounds("stash_external_notice").is_none()
            && cx.debug_bounds("stash_select_all").is_some()
    });
}

#[gpui::test]
fn warns_before_submit_and_keeps_other_line_choices_on_refresh(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    fs::write(root.join("new.txt"), "external!\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_refresh");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(!host.can_submit_stash(app));
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
    });
    click_debug_selector(cx, "stash_go");
    assert!(git(root, &["stash", "list"]).is_empty());
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    assert!(cx.debug_bounds("stash_patch_7").is_some());
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Mixed);
        assert!(host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(root, &["show", "stash:a.txt"]), b"base\nstaged\ntwo\n");
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"base\none\n");
    assert_eq!(fs::read(root.join("new.txt")).unwrap(), b"external!\n");
}

#[gpui::test]
fn detects_index_content_changes_even_when_both_statuses_are_unchanged(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    let before = git(root, &["status", "--porcelain"]);
    let path = root.join("a.txt");
    let worktree = fs::read(&path).unwrap();
    fs::write(&path, "base\nsecond\n").unwrap();
    git(root, &["add", "a.txt"]);
    fs::write(&path, worktree).unwrap();
    assert_eq!(git(root, &["status", "--porcelain"]), before);
    report_change(&view, cx, repo_id, RepoExternalChange::index());
    wait_for_stash_control(cx, "stash_external_notice");
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Checked);
        assert!(host.can_submit_stash(app));
    });
}

#[gpui::test]
fn refresh_lists_new_files_unchecked_and_drops_deleted_paths(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_1");
    wait_for_stash_control(cx, "diff_search_toggle");
    fs::remove_file(root.join("new.txt")).unwrap();
    fs::write(root.join("other.txt"), "later\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_refresh");
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    assert!(cx.debug_bounds("diff_search_toggle").is_none());
    click_debug_selector(cx, "stash_check_1");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("other.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
    });
}

#[gpui::test]
fn refresh_reloads_the_open_patch_and_only_stashes_newly_checked_lines(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_check_1");
    click_debug_selector(cx, "stash_file_0");
    wait_for_stash_control(cx, "stash_patch_7");
    click_debug_selector(cx, "stash_patch_7");
    assert!(cx.debug_bounds("stash_patch_9").is_none());
    fs::write(root.join("a.txt"), "base\nstaged\none\ntwo\nthree\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_refresh");
    click_debug_selector(cx, "stash_refresh");
    wait_for_stash_control(cx, "stash_patch_9");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert!(!host.can_submit_stash(app));
    });
    click_debug_selector(cx, "stash_patch_9");
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(git(root, &["show", "stash:a.txt"]), b"base\nthree\n");
    assert_eq!(git(root, &["show", ":a.txt"]), b"base\nstaged\n");
    assert_eq!(
        fs::read(root.join("a.txt")).unwrap(),
        b"base\nstaged\none\ntwo\n"
    );
}

#[gpui::test]
fn later_additions_never_silently_join_the_stash(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    fs::write(root.join("other.txt"), "later\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_external_notice");
    cx.update(|_, app| assert!(view.read(app).popover_host.read(app).can_submit_stash(app)));
    click_debug_selector(cx, "stash_go");
    wait_for_stash_close(&view, cx);
    assert_eq!(
        git(root, &["ls-tree", "--name-only", "stash^3"]),
        b"new.txt\n"
    );
    assert_eq!(fs::read(root.join("other.txt")).unwrap(), b"later\n");
}

#[gpui::test]
fn an_empty_draft_reports_files_restored_by_an_external_apply(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    git(dir.path(), &["stash", "push", "-q", "--include-untracked"]);
    report_change(&view, cx, repo_id, RepoExternalChange::all());
    wait_for_stash_control(cx, "stash_refresh");
    click_debug_selector(cx, "stash_refresh");
    wait_for_stash_control(cx, "stash_empty");
    assert!(cx.debug_bounds("stash_select_all").is_none());
    git(dir.path(), &["stash", "apply", "--index"]);
    report_change(&view, cx, repo_id, RepoExternalChange::all());
    wait_for_stash_control(cx, "stash_refresh");
    assert!(cx.debug_bounds("stash_empty").is_none());
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert!(!host.can_submit_stash(app));
    });
}

#[gpui::test]
fn retry_keeps_the_draft_after_a_temporary_index_conflict(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let root = dir.path();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_check_1");
    let initial = String::from_utf8(git(root, &["write-tree"])).unwrap();
    git(root, &["add", "a.txt"]);
    let other = String::from_utf8(git(root, &["write-tree"])).unwrap();
    git(
        root,
        &["read-tree", "-m", "HEAD", other.trim(), initial.trim()],
    );
    report_change(&view, cx, repo_id, RepoExternalChange::index());
    wait_for_stash_control(cx, "stash_refresh");
    cx.update(|_, app| assert!(!view.read(app).popover_host.read(app).can_submit_stash(app)));
    git(root, &["read-tree", initial.trim()]);
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert!(host.can_submit_stash(app));
    });
}

#[gpui::test]
fn changing_head_requires_a_new_selection_and_keeps_the_name(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    click_debug_selector(cx, "stash_file_2");
    wait_for_stash_control(cx, "stash_patch_4");
    git(dir.path(), &["commit", "-qm", "external"]);
    report_change(&view, cx, repo_id, RepoExternalChange::git_state());
    wait_for_stash_control(cx, "stash_refresh");
    cx.update(|_, app| assert!(!view.read(app).popover_host.read(app).can_submit_stash(app)));
    click_debug_selector(cx, "stash_refresh");
    wait_for_review(cx);
    wait_for_stash_control(cx, "stash_patch_7");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Clear);
        assert_eq!(host.stash_file_state("new.txt"), CheckState::Clear);
        assert_eq!(host.stash_message_input.read(app).text(), "part");
        assert!(!host.can_submit_stash(app));
    });
}

#[gpui::test]
fn reverting_an_external_edit_restores_the_original_draft(cx: &mut gpui::TestAppContext) {
    let (dir, store, events, repo_id) = stash_store();
    let path = dir.path().join("a.txt");
    let original = fs::read(&path).unwrap();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    fs::write(&path, "base\nstaged\none\nnew\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_external_notice");
    fs::write(&path, original).unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::all());
    wait_for_review(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(host.stash_file_state("a.txt"), CheckState::Checked);
        assert!(host.can_submit_stash(app));
    });
}

#[gpui::test]
fn refresh_during_a_preview_load_resumes_the_queue_on_the_new_snapshot(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let (dir, store, events, repo_id) = stash_store();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    open_named_stash(&view, cx, StashSeed::All);
    fs::write(dir.path().join("a.txt"), "base\nstaged\nupdated\n").unwrap();
    report_change(&view, cx, repo_id, RepoExternalChange::worktree());
    wait_for_stash_control(cx, "stash_refresh");
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            super::while_worker_is_paused(&store, || {
                host.open_stash_file("a.txt".into(), DiffArea::Unstaged, window, cx);
                host.refresh_stash(window, cx);
            });
        })
    });
    let wait = |cx: &mut VisualTestContext, path: &str| {
        let expected = DiffTarget::working_tree(path.into(), DiffArea::Unstaged);
        wait_until("preview after refreshing the draft", || {
            cx.run_until_parked();
            refresh_and_draw(cx);
            cx.update(|_, app| {
                host.read(app)
                    .stash_preview_renderer()
                    .is_some_and(|renderer| {
                        renderer.read(app).rendered_diff_target() == Some(&expected)
                    })
            })
        });
    };
    wait(cx, "a.txt");
    cx.update(|window, app| {
        host.update(app, |host, cx| {
            host.open_stash_file("new.txt".into(), DiffArea::Unstaged, window, cx);
        })
    });
    wait(cx, "new.txt");
}

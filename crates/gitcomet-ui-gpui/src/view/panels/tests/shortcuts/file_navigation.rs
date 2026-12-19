//! File and change navigation from every focus context.

use super::*;

fn set_change_tracking_view_for_test(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    next: ChangeTrackingView,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| this.set_change_tracking_view(next, cx));
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn active_commit_diff_target_path(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
) -> Option<std::path::PathBuf> {
    cx.update(|_window, app| {
        let root = view.read(app);
        let repo_id = root.state.active_repo?;
        let repo = root.state.repos.iter().find(|repo| repo.id == repo_id)?;
        match repo.diff_state.diff_target.clone()? {
            DiffTarget::Commit { path, .. } => Some(path),
            _ => None,
        }
    })
}

fn set_diff_selection_area(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    anchor: Option<usize>,
    range: Option<(usize, usize)>,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.diff_selection_anchor = anchor;
                pane.diff_selection_range = range;
                cx.notify();
            });
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
}

fn three_hunk_diff(target: DiffTarget) -> gitcomet_core::domain::Diff {
    let mut diff = two_hunk_diff(target);
    diff.lines.extend([
        gitcomet_core::domain::DiffLine {
            kind: gitcomet_core::domain::DiffLineKind::Context,
            text: " unchanged again".into(),
        },
        gitcomet_core::domain::DiffLine {
            kind: gitcomet_core::domain::DiffLineKind::Hunk,
            text: "@@ -20 +20 @@".into(),
        },
        gitcomet_core::domain::DiffLine {
            kind: gitcomet_core::domain::DiffLineKind::Remove,
            text: "-old three".into(),
        },
        gitcomet_core::domain::DiffLine {
            kind: gitcomet_core::domain::DiffLineKind::Add,
            text: "+new three".into(),
        },
    ]);
    diff
}

#[gpui::test]
fn split_untracked_file_navigation_stays_within_untracked_section(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(703);
    let commit_id = CommitId("cafebabecafebabe".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_split_untracked_nav",
        std::process::id()
    ));
    let untracked_a = std::path::PathBuf::from("new-a.txt");
    let tracked = std::path::PathBuf::from("src/lib.rs");
    let untracked_b = std::path::PathBuf::from("new-b.txt");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: untracked_a.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Untracked,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: tracked.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: untracked_b.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Untracked,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        untracked_a.clone(),
        DiffArea::Unstaged,
    ));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    set_change_tracking_view_for_test(cx, &view, ChangeTrackingView::SplitUntracked);

    let moved = cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.try_select_adjacent_diff_file(repo_id, 1, window, cx)
        })
    });
    assert!(
        moved,
        "expected adjacent navigation to move to the next untracked row"
    );
}

#[gpui::test]
fn split_tracked_file_navigation_does_not_cross_into_untracked_section(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(704);
    let commit_id = CommitId("deadc0dedeadc0de".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_split_tracked_nav",
        std::process::id()
    ));
    let untracked = std::path::PathBuf::from("new-a.txt");
    let tracked_a = std::path::PathBuf::from("src/lib.rs");
    let tracked_b = std::path::PathBuf::from("src/main.rs");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: untracked.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Untracked,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: tracked_a.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: tracked_b.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        tracked_a.clone(),
        DiffArea::Unstaged,
    ));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    set_change_tracking_view_for_test(cx, &view, ChangeTrackingView::SplitUntracked);

    let moved = cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.try_select_adjacent_diff_file(repo_id, -1, window, cx)
        })
    });
    assert!(
        !moved,
        "tracked-section navigation should not jump into the split untracked section"
    );
}

#[gpui::test]
fn commit_details_file_navigation_scrolls_selected_row_into_view(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(7051);
    let commit_id = CommitId("fedcba0987654321".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_details_file_nav_scroll",
        std::process::id()
    ));
    let files = (0..64)
        .map(|ix| {
            CommitFileChange::new(
                std::path::PathBuf::from(format!("src/commit_nav/file_{ix:02}.rs")),
                FileStatusKind::Modified,
            )
        })
        .collect::<Vec<_>>();
    let start_ix = 40usize;
    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.history_state.selected_commit = Some(commit_id.clone());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit_id.clone(),
        message: "subject".into(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: "2026-04-14 12:00:00 +0300".into(),
        committed_at_unix: 0,
        parent_ids: vec![],
        files: files.clone(),
    }));
    repo.diff_state.diff_target = Some(DiffTarget::commit(
        commit_id.clone(),
        files[start_ix].path.clone(),
    ));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.simulate_resize(gpui::size(px(1024.0), px(420.0)));
    draw_and_drain_test_window(cx);

    let initial_offset_y = cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        uniform_list_offset(&pane.commit_files_scroll).y
    });
    assert_eq!(
        initial_offset_y,
        px(0.0),
        "expected the commit-details file list to start at the top"
    );

    let moved = cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.try_select_adjacent_diff_file(repo_id, 1, window, cx)
        })
    });
    assert!(
        moved,
        "expected commit-details adjacent navigation to succeed"
    );
    draw_and_drain_test_window(cx);

    let offset_y = cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        uniform_list_offset(&pane.commit_files_scroll).y
    });
    assert!(
        offset_y < px(0.0),
        "expected commit-details file navigation to scroll the selected row into view (offset_y={offset_y:?})",
    );
}

#[gpui::test]
fn commit_details_file_list_keys_preview_without_moving_focus(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(7053);
    let commit_id = CommitId("0123456789abcdef".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_details_diff_keys",
        std::process::id()
    ));
    let files = (0..64)
        .map(|ix| {
            let kind = if ix == 1 {
                FileStatusKind::Added
            } else {
                FileStatusKind::Modified
            };
            CommitFileChange::new(
                std::path::PathBuf::from(format!("src/commit_keys/file_{ix:02}.rs")),
                kind,
            )
        })
        .collect::<Vec<_>>();
    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.history_state.selected_commit = Some(commit_id.clone());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit_id.clone(),
        message: "subject".into(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: "2026-04-14 12:00:00 +0300".into(),
        committed_at_unix: 0,
        parent_ids: vec![],
        files: files.clone(),
    }));
    repo.diff_state.diff_target =
        Some(DiffTarget::commit(commit_id.clone(), files[0].path.clone()));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_for_test(cx);
    cx.simulate_resize(gpui::size(px(1024.0), px(900.0)));
    draw_and_drain_test_window(cx);
    cx.update(|window, app| {
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.file_list_layout = FileListLayout::Flat;
            pane.focus_review_files(None, window, cx);
        });
    });
    draw_and_drain_test_window(cx);

    // Presses `key` and waits for the store to open `files[expected]`.
    let press = |cx: &mut gpui::VisualTestContext, key: &str, expected: usize| {
        cx.simulate_keystrokes(key);
        draw_and_drain_test_window(cx);
        wait_until_store_diff_target_path(cx, &view, files[expected].path.as_path());
        sync_store_snapshot(cx, &view);
        assert_eq!(
            active_commit_diff_target_path(cx, &view),
            Some(files[expected].path.clone()),
            "after `{key}`"
        );
    };
    let unchanged = |cx: &mut gpui::VisualTestContext, key: &str, expected: usize| {
        cx.simulate_keystrokes(key);
        draw_and_drain_test_window(cx);
        sync_store_snapshot(cx, &view);
        assert_eq!(
            active_commit_diff_target_path(cx, &view),
            Some(files[expected].path.clone()),
            "`{key}` must not move"
        );
    };

    press(cx, "down", 1);
    press(cx, "down", 2);
    press(cx, "up", 1);
    press(cx, "up", 0);
    unchanged(cx, "up", 0);

    cx.simulate_keystrokes("pagedown");
    draw_and_drain_test_window(cx);
    wait_until(cx, "page down to leave the first files", |cx| {
        sync_store_snapshot(cx, &view);
        active_commit_diff_target_path(cx, &view)
            .is_some_and(|path| path != files[0].path && path != files[1].path)
    });
    let page_ix = files
        .iter()
        .position(|file| Some(&file.path) == active_commit_diff_target_path(cx, &view).as_ref())
        .unwrap();
    assert!(page_ix > 2 && page_ix < 63, "page_ix={page_ix}");

    press(cx, "end", 63);
    let offset_y = cx.update(|_window, app| {
        let pane = view.read(app).details_pane.read(app);
        uniform_list_offset(&pane.commit_files_scroll).y
    });
    assert!(offset_y < px(0.0), "offset_y={offset_y:?}");
    press(cx, "home", 0);
    unchanged(cx, "shift-down", 0);

    cx.update(|window, app| {
        let focus = view
            .read(app)
            .details_pane
            .read(app)
            .review_file_focus(crate::view::rows::FileListId::CommitFiles)
            .clone();
        assert!(focus.is_focused(window), "the file list keeps focus");
    });
}

#[gpui::test]
fn commit_details_text_input_f4_navigates_files_without_stealing_focus(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(7052);
    let commit_id = CommitId("1122334455667788".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_details_input_nav",
        std::process::id()
    ));
    let files = vec![
        CommitFileChange::new(
            std::path::PathBuf::from("src/commit_details/first.rs"),
            FileStatusKind::Modified,
        ),
        CommitFileChange::new(
            std::path::PathBuf::from("src/commit_details/second.rs"),
            FileStatusKind::Modified,
        ),
    ];

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.history_state.selected_commit = Some(commit_id.clone());
    repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
        id: commit_id.clone(),
        message: "subject".into(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: "2026-04-14 12:00:00 +0300".into(),
        committed_at_unix: 0,
        parent_ids: vec![],
        files: files.clone(),
    }));
    repo.diff_state.diff_target =
        Some(DiffTarget::commit(commit_id.clone(), files[0].path.clone()));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                let focus = pane.commit_details_message_input.read(cx).focus_handle();
                window.focus(&focus, cx);
            });
        });
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, files[1].path.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_commit_diff_target_path(cx, &view),
        Some(files[1].path.clone()),
        "expected F4 from commit-details text input to select the next commit file"
    );
    cx.update(|window, app| {
        let focus = view
            .read(app)
            .details_pane
            .read(app)
            .commit_details_message_input
            .read(app)
            .focus_handle();
        assert!(
            focus.is_focused(window),
            "expected commit-details message input to keep focus after F4 navigation"
        );
    });
}

/// The comparison view's file list navigates like commit details: the diff
/// toolbar offers prev/next arrows, and F4/F1 step through the drawn rows.
#[gpui::test]
fn comparison_diff_steps_through_range_files_with_arrows_and_f1_f4(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70521);
    let tip = CommitId("aabbccddeeff0011".into());
    let base = CommitId("1100ffeeddccbbaa".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_comparison_file_nav",
        std::process::id()
    ));
    let files: Vec<CommitFileChange> = ["src/range/a.rs", "src/range/b.rs", "src/range/c.rs"]
        .into_iter()
        .map(|path| CommitFileChange::new(std::path::PathBuf::from(path), FileStatusKind::Modified))
        .collect();
    let range_target = |path: &std::path::Path| {
        DiffTarget::commit_range(base.clone(), Some(tip.clone()), Some(path.to_path_buf()))
    };

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &tip);
    repo.history_state.range_selection = Some(gitcomet_state::model::RangeSelection::new(
        base.clone(),
        Some(tip.clone()),
        "base".into(),
        "tip".into(),
    ));
    repo.history_state.range_files = Loadable::Ready(Arc::new(files.clone()));
    repo.history_state.range_files_rev = 1;
    repo.diff_state.diff_target = Some(range_target(&files[1].path));
    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_for_test(cx);
    // Where a row click leaves focus.
    focus_diff_panel(cx, &view);

    assert_eq!(drawn_file_arrows(cx, &view), Some((true, true)));
    assert_eq!(
        diff_bar_position(cx, &view).as_deref(),
        Some("2 of 3 files")
    );
    assert!(
        cx.debug_bounds("diff_bar_stage").is_none(),
        "a comparison has nothing to stage"
    );
    // The header's icon knows the file from the comparison's list.
    assert!(cx.debug_bounds("diff_title_icon").is_some());
    let icon = cx.debug_bounds("diff_title_icon").unwrap();
    let text = cx.debug_bounds("diff_title_text").unwrap();
    assert!(
        (f32::from(icon.center().y - text.center().y)).abs() < 1.0,
        "file icon and path share a centre: {icon:?}, {text:?}"
    );
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .diff_renderer
            .read(app)
            .rendered_file_change()),
        Some((FileStatusKind::Modified, false))
    );

    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, files[2].path.as_path());
    sync_store_snapshot(cx, &view);
    assert_eq!(
        cx.update(|_window, app| {
            let root = view.read(app);
            root.state.repos[0].diff_state.diff_target.clone()
        }),
        Some(range_target(&files[2].path)),
        "expected F4 to open the next comparison file"
    );
    assert_eq!(
        drawn_file_arrows(cx, &view),
        Some((true, false)),
        "the last comparison file has no next file"
    );
    assert_eq!(
        diff_bar_position(cx, &view).as_deref(),
        Some("3 of 3 files")
    );
    // A click on the disabled arrow goes nowhere.
    let next = cx
        .debug_bounds("diff_next_file")
        .expect("disabled, not hidden");
    cx.simulate_click(next.center(), gpui::Modifiers::default());
    draw_and_drain_test_window(cx);
    sync_store_snapshot(cx, &view);
    assert_eq!(
        cx.update(|_window, app| view.read(app).state.repos[0].diff_state.diff_target.clone()),
        Some(range_target(&files[2].path))
    );

    cx.simulate_keystrokes("f1");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, files[1].path.as_path());
    sync_store_snapshot(cx, &view);
    assert_eq!(drawn_file_arrows(cx, &view), Some((true, true)));

    cx.simulate_keystrokes("down");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, files[2].path.as_path());
}

#[gpui::test]
fn commit_message_text_input_change_navigation_shortcuts_move_diff_without_stealing_focus(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70532);
    let commit_id = CommitId("8899aabbccddef11".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_message_change_nav",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");

    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );
    repo.diff_state.diff = Loadable::Ready(
        three_hunk_diff(DiffTarget::working_tree(path.clone(), DiffArea::Unstaged)).into(),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));
    focus_commit_message_input(cx, &view);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.rebuild_diff_cache(cx);
                pane.ensure_diff_visible_indices();
                cx.notify();
            });
        });
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    wait_for_main_pane_condition(
        cx,
        &view,
        "diff rows for text-input change navigation",
        |pane| pane.diff_visible_len() > 0,
        |pane| {
            format!(
                "diff_visible_len={} diff_target={:?}",
                pane.diff_visible_len(),
                pane.active_repo()
                    .and_then(|repo| repo.diff_state.diff_target.clone())
            )
        },
    );

    set_diff_selection_anchor(cx, &view, None);
    cx.simulate_keystrokes("f7");
    draw_and_drain_test_window(cx);
    let first_change = diff_selection_anchor(cx, &view)
        .expect("expected F7 from commit-message input to navigate to the first diff change");

    set_diff_selection_anchor(cx, &view, Some(first_change));
    cx.simulate_keystrokes("f7");
    draw_and_drain_test_window(cx);
    let second_change = diff_selection_anchor(cx, &view)
        .expect("expected F7 from commit-message input to reach the second diff change");
    assert!(
        second_change > first_change,
        "expected a later diff change target after the second F7 navigation"
    );

    set_diff_selection_area(
        cx,
        &view,
        Some(first_change),
        Some((first_change, second_change)),
    );
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);
    let third_change = diff_selection_anchor(cx, &view)
        .expect("expected F3 from a selected diff area to reach the third diff change");
    assert!(
        third_change > second_change,
        "expected F3 to continue after the selected diff area"
    );
    assert_eq!(
        diff_selection_range(cx, &view),
        None,
        "expected F3 to replace the selected diff area with an anchor on the target change"
    );

    set_diff_selection_area(
        cx,
        &view,
        Some(third_change),
        Some((second_change, third_change)),
    );
    cx.simulate_keystrokes("f2");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        Some(first_change),
        "expected F2 to continue before the selected diff area"
    );
    assert_eq!(
        diff_selection_range(cx, &view),
        None,
        "expected F2 to replace the selected diff area with an anchor on the target change"
    );

    set_diff_text_selection_on_row(cx, &view, second_change);
    assert!(
        diff_text_has_selection(cx, &view),
        "expected test setup to create a diff text selection"
    );
    cx.simulate_keystrokes("f2");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        Some(first_change),
        "expected F2 from commit-message input to fall back to the previous diff change when search is inactive"
    );
    assert!(
        !diff_text_has_selection(cx, &view),
        "expected F2 to clear the active diff text selection"
    );
    assert!(
        commit_message_input_is_focused(cx, &view),
        "expected commit-message input to keep focus after F2 change navigation"
    );

    set_diff_text_selection_on_row(cx, &view, second_change);
    assert!(
        diff_text_has_selection(cx, &view),
        "expected test setup to create a diff text selection"
    );
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        Some(third_change),
        "expected F3 from commit-message input to continue after the selected diff text"
    );
    assert!(
        !diff_text_has_selection(cx, &view),
        "expected F3 to clear the active diff text selection"
    );
    assert!(
        commit_message_input_is_focused(cx, &view),
        "expected commit-message input to keep focus after F3 change navigation"
    );

    set_diff_selection_anchor(cx, &view, Some(second_change));
    cx.simulate_keystrokes("shift-f7");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        Some(first_change),
        "expected Shift-F7 from commit-message input to navigate to the previous diff change"
    );

    set_diff_selection_anchor(cx, &view, Some(second_change));
    cx.simulate_keystrokes("alt-up");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        Some(second_change),
        "Alt-Up in a text input must not navigate the diff"
    );

    set_diff_selection_anchor(cx, &view, None);
    cx.simulate_keystrokes("alt-down");
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_selection_anchor(cx, &view),
        None,
        "Alt-Down in a text input must not navigate the diff"
    );
    assert!(
        commit_message_input_is_focused(cx, &view),
        "expected commit-message input to keep focus after change-navigation shortcuts"
    );
}

#[gpui::test]
fn create_branch_popover_text_input_f4_navigates_diff_without_closing_popover(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(7054);
    let commit_id = CommitId("0102030405060708".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_create_branch_f4",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: first.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: second.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(first.clone(), DiffArea::Unstaged));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id: RepoId(1),
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        let focus = view
            .read(app)
            .popover_host
            .read(app)
            .create_branch_input_focus_handle_for_test(app);
        assert!(
            focus.is_focused(window),
            "expected create-branch input to hold focus before navigation"
        );
    });

    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert!(
        popover_is_open(cx, &view),
        "expected create-branch popover to remain open after F4 diff navigation"
    );
    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected F4 from create-branch input to select the next diff target"
    );
    cx.update(|window, app| {
        let focus = view
            .read(app)
            .popover_host
            .read(app)
            .create_branch_input_focus_handle_for_test(app);
        assert!(
            focus.is_focused(window),
            "expected create-branch input to keep focus after F4 navigation"
        );
    });
}

#[gpui::test]
fn create_branch_popover_text_input_f1_navigates_previous_diff_without_closing_popover(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70541);
    let commit_id = CommitId("0102030405060718".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_create_branch_f1",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");

    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second.clone()],
        &second,
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateBranchFromRefPrompt {
                        repo_id: RepoId(1),
                        target: "HEAD".to_string(),
                        source_selectable: false,
                        name_prefix: String::new(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        let focus = view
            .read(app)
            .popover_host
            .read(app)
            .create_branch_input_focus_handle_for_test(app);
        assert!(
            focus.is_focused(window),
            "expected create-branch input to hold focus before previous-file navigation"
        );
    });

    cx.simulate_keystrokes("f1");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, first.as_path());
    sync_store_snapshot(cx, &view);

    assert!(
        popover_is_open(cx, &view),
        "expected create-branch popover to remain open after F1 diff navigation"
    );
    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(first),
        "expected F1 from create-branch input to select the previous diff target"
    );
    cx.update(|window, app| {
        let focus = view
            .read(app)
            .popover_host
            .read(app)
            .create_branch_input_focus_handle_for_test(app);
        assert!(
            focus.is_focused(window),
            "expected create-branch input to keep focus after F1 navigation"
        );
    });
}

#[gpui::test]
fn non_text_context_menu_focus_f4_uses_app_level_diff_navigation(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70561);
    let commit_id = CommitId("abcdef0011223355".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_context_menu_f4",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second.clone()],
        &first,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_for_test(cx);
    open_change_tracking_settings_popover(cx, &view);

    assert!(
        popover_is_open(cx, &view),
        "expected the change-tracking context menu to remain open before F4"
    );
    assert!(
        !diff_panel_is_focused(cx, &view),
        "expected context-menu focus to exercise the app-level shortcut fallback"
    );

    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected F4 from non-text context-menu focus to select the next diff target"
    );
    assert!(
        popover_is_open(cx, &view),
        "expected app-level F4 navigation not to dismiss an unrelated context menu"
    );
}

#[gpui::test]
fn switching_diff_content_mode_restores_diff_panel_focus_for_change_navigation(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70566);
    let commit_id = CommitId("abcdef00112233aa".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_diff_content_focus_switch",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/lib.rs");
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&path),
        &path,
    );
    repo.diff_state.diff = Loadable::Ready(
        two_hunk_diff(DiffTarget::working_tree(path.clone(), DiffArea::Unstaged)).into(),
    );
    repo.diff_state.diff_rev = repo.diff_state.diff_rev.wrapping_add(1);
    repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.rebuild_diff_cache(cx);
                pane.ensure_diff_visible_indices();
                cx.notify();
            });
        });
        let _ = window.draw(app);
    });
    draw_and_drain_test_window(cx);
    focus_diff_panel(cx, &view);
    assert!(
        diff_panel_is_focused(cx, &view),
        "expected the diff panel to be focused before opening diff mode settings"
    );

    open_popover_for_test(cx, &view, PopoverKind::DiffMenu(DiffMenu::ContentMode));
    assert!(
        popover_is_open(cx, &view),
        "expected the diff mode settings popover to open"
    );
    assert!(
        !diff_panel_is_focused(cx, &view),
        "expected the diff mode settings popover to move focus away from the diff panel"
    );

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_activate_action(
                    ContextMenuAction::SetDiffContentMode {
                        mode: DiffContentMode::Collapsed,
                    },
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });
    draw_and_drain_test_window(cx);
    wait_for_main_pane_condition(
        cx,
        &view,
        "collapsed diff content mode with navigable changes",
        |pane| {
            pane.diff_content_mode == DiffContentMode::Collapsed
                && pane.diff_nav_entries().len() >= 2
        },
        |pane| {
            (
                pane.diff_content_mode,
                pane.diff_visible_len(),
                pane.diff_nav_entries(),
            )
        },
    );

    assert!(
        !popover_is_open(cx, &view),
        "expected selecting a diff mode to close the popover"
    );
    assert!(
        diff_panel_is_focused(cx, &view),
        "expected selecting a diff mode to restore diff-panel focus"
    );
    assert_eq!(
        cx.update(|_window, app| crate::view::test_support::diff_content_mode(view.read(app))),
        DiffContentMode::Collapsed,
        "expected selecting the collapsed entry to update the global diff content mode"
    );

    // Nothing is focused after the mode switch, so the first F3 lands on the
    // first change and the second on the next one.
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);
    let first_change = diff_selection_anchor(cx, &view)
        .expect("expected F3 after closing diff mode settings to navigate to a change");
    cx.simulate_keystrokes("f3");
    draw_and_drain_test_window(cx);
    let next_change = diff_selection_anchor(cx, &view)
        .expect("expected a second F3 to navigate to the next change");
    assert!(
        next_change > first_change,
        "expected each F3 to move one change forward"
    );

    cx.simulate_keystrokes("f2");
    draw_and_drain_test_window(cx);
    let previous_change = diff_selection_anchor(cx, &view)
        .expect("expected F2 after closing diff mode settings to navigate to a change");
    assert_eq!(
        previous_change, first_change,
        "expected F2 after closing diff mode settings to refresh and move to the previous change"
    );
}

#[gpui::test]
fn switching_change_tracking_view_restores_diff_panel_focus_for_adjacent_navigation(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(705);
    let commit_id = CommitId("1234567812345678".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_change_tracking_focus_switch",
        std::process::id()
    ));
    let untracked_a = std::path::PathBuf::from("new-a.txt");
    let tracked = std::path::PathBuf::from("src/lib.rs");
    let untracked_b = std::path::PathBuf::from("new-b.txt");

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: untracked_a.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Untracked,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: tracked,
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: untracked_b.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Untracked,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(
        untracked_a.clone(),
        DiffArea::Unstaged,
    ));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    focus_diff_panel(cx, &view);
    assert!(
        diff_panel_is_focused(cx, &view),
        "expected the diff panel to be focused before opening change-tracking settings"
    );

    open_change_tracking_settings_popover(cx, &view);
    assert!(
        popover_is_open(cx, &view),
        "expected the change-tracking settings popover to open"
    );
    assert!(
        !diff_panel_is_focused(cx, &view),
        "expected opening the change-tracking settings popover to move focus away from the diff panel"
    );

    cx.simulate_keystrokes("s");
    draw_and_drain_test_window(cx);

    assert_eq!(
        cx.update(|_window, app| {
            crate::view::test_support::change_tracking_view(view.read(app))
        }),
        ChangeTrackingView::SplitUntracked,
        "expected selecting the split view menu entry to update the change-tracking layout"
    );
    assert!(
        !popover_is_open(cx, &view),
        "expected the change-tracking settings popover to close after selecting split view"
    );
    assert!(
        diff_panel_is_focused(cx, &view),
        "expected closing the change-tracking settings popover to restore diff-panel focus"
    );
    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(untracked_a),
        "expected the active diff target to stay selected after switching to split view"
    );

    let moved = cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.try_select_adjacent_diff_file(repo_id, 1, window, cx)
        })
    });
    assert!(
        moved,
        "expected adjacent navigation to keep working immediately after switching to split view"
    );
}

#[gpui::test]
fn image_toolbar_preserves_file_navigation_and_staging_at_normal_window_widths(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let dir = tempfile::tempdir().unwrap();
    let paths = ["first.png", "second.png", "third.png"].map(std::path::PathBuf::from);
    let mut repo = simple_worktree_repo(
        RepoId(70569),
        dir.path(),
        &CommitId("abcdef001122338d".into()),
        &paths,
        &paths[1],
    );
    let pixels = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 0, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    repo.diff_state.diff_file_rev = 1;
    repo.diff_state.diff_file_image =
        Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffImage {
            path: paths[1].clone(),
            old: Some(bytes.get_ref().clone()),
            new: Some(bytes.into_inner()),
            ..Default::default()
        })));
    apply_state(cx, &view, app_state_with_active_repo(repo));
    wait_for_file_image_diff_cache(cx, &view, "image toolbar layout", |pane| {
        pane.file_image_diff_cache_complete
    });

    for width in [1280.0, 1100.0, 1600.0] {
        cx.simulate_resize(gpui::size(px(width), px(900.0)));
        draw_and_drain_test_window(cx);
        let bar = cx.debug_bounds("diff_bottom_bar").unwrap();
        let mut controls = Vec::new();
        for selector in [
            "diff_prev_file",
            "diff_next_file",
            "diff_bar_position",
            "diff_bar_stage_frame",
            "image_sampling",
            "image_zoom_out",
            "image_zoom",
            "image_zoom_in",
            "image_fit",
            "image_native",
            "image_link",
        ] {
            let bounds = cx.debug_bounds(selector).unwrap();
            assert!(
                bounds.left() >= bar.left()
                    && bounds.right() <= bar.right()
                    && bounds.top() >= bar.top()
                    && bounds.bottom() <= bar.bottom(),
                "{selector} must fit the bar at {width}px: {bounds:?} vs {bar:?}"
            );
            for (other, other_bounds) in &controls {
                assert!(
                    !bounds.intersects(other_bounds),
                    "{selector} overlaps {other} at {width}px: {bounds:?} vs {other_bounds:?}"
                );
            }
            controls.push((selector, bounds));
        }
    }

    cx.simulate_resize(gpui::size(px(1280.0), px(900.0)));
    draw_and_drain_test_window(cx);
    let button = cx.debug_bounds("diff_bar_stage").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, &paths[2]);
}

fn assert_diff_tooltips(cx: &mut gpui::VisualTestContext, controls: &[(&'static str, &str)]) {
    for &(selector, expected) in controls {
        assert_eq!(
            crate::kit::test_support::hover_tooltip(cx, selector).as_deref(),
            Some(expected),
            "{selector}"
        );
    }
}

#[gpui::test]
fn diff_controls_show_shortcuts_or_explain_why_they_are_disabled(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70568);
    let commit_id = CommitId("abcdef001122338c".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_diff_control_keys",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second],
        &first,
    );
    // Format controls require resolved source metadata, as real loads supply.
    std::fs::create_dir_all(&workdir).unwrap();
    let source = |name: &str, contents: &str| {
        let path = workdir.join(name);
        std::fs::write(&path, contents).unwrap();
        gitcomet_core::domain::FileDiffTextSource::new(path).with_format(
            gitcomet_core::text_format::SideTextFormat::utf8(
                gitcomet_core::text_format::LineEndingStats {
                    lf: 1,
                    ..Default::default()
                },
            ),
        )
    };
    repo.diff_state.diff_file = Loadable::Ready(Some(Arc::new(
        gitcomet_core::domain::FileDiffText::new_sources(
            first.clone(),
            Some(source("old.rs", "old\n")),
            Some(source("new.rs", "new\n")),
        ),
    )));
    repo.diff_state.diff_file_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
    draw_and_drain_test_window(cx);

    let bar = cx.debug_bounds("diff_bottom_bar").unwrap();
    let format = cx
        .debug_bounds("text_format_strip")
        .expect("the format items");
    let stage = cx.debug_bounds("diff_bar_stage_frame").unwrap();
    assert!(
        (f32::from(bar.center().x - format.center().x)).abs() < 1.0,
        "format items centred: {format:?} in {bar:?}"
    );
    assert!(
        (f32::from(bar.right() - stage.right()) - 8.0).abs() < 1.0,
        "Stage at the right edge: {stage:?} in {bar:?}"
    );

    let alt = crate::kit::components::alt_shortcut;
    assert_diff_tooltips(
        cx,
        &[
            ("diff_prev_file", "There is no previous file in this list."),
            (
                "diff_next_file",
                &format!("Next file (F4 / {})", alt("Down")),
            ),
            ("diff_bar_stage", "Stage this file (Space)"),
            (
                "diff_prev_hunk",
                "There is no previous change in this file.",
            ),
            ("diff_split", &format!("Split diff view ({})", alt("S"))),
            (
                "diff_edit",
                &format!("Edit the working-tree file ({})", alt("E")),
            ),
        ],
    );
}

#[gpui::test]
fn diff_navigation_hints_at_the_last_file_and_change(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let dir = tempfile::tempdir().unwrap();
    let paths = ["src/first.rs", "src/lib.rs"].map(std::path::PathBuf::from);
    let mut repo = simple_worktree_repo(
        RepoId(70570),
        dir.path(),
        &CommitId("abcdef001122338e".into()),
        &paths,
        &paths[1],
    );
    let target = repo.diff_state.diff_target.clone().unwrap();
    repo.diff_state.diff = Loadable::Ready(two_hunk_diff(target).into());
    apply_state(cx, &view, app_state_with_active_repo(repo));
    let renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.rebuild_diff_cache(cx);
            pane.ensure_diff_visible_indices();
            cx.notify();
        });
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "both changes on the second file",
        |pane| pane.diff_nav_entries().len() == 2,
        |pane| pane.diff_nav_entries(),
    );
    assert_diff_tooltips(cx, &[("diff_next_hunk", "Next change (F3 / F7 / Down)")]);

    let last = cx.update(|_, app| renderer.read(app).diff_nav_entries()[1]);
    set_diff_selection_anchor(cx, &view, Some(last));
    let alt = crate::kit::components::alt_shortcut;
    assert_diff_tooltips(
        cx,
        &[
            (
                "diff_prev_file",
                &format!("Previous file (F1 / {})", alt("Up")),
            ),
            ("diff_next_file", "There is no next file in this list."),
            ("diff_prev_hunk", "Previous change (F2 / Shift+F7 / Up)"),
            ("diff_next_hunk", "There is no next change in this file."),
        ],
    );
}

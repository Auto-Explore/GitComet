//! Staging and conflict shortcuts: space/Ctrl+S staging, conflict navigation.

use super::*;

#[gpui::test]
fn semantic_conflict_navigation_handles_automatic_deltas_and_projection_rebuilds(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70544);
    let commit_id = CommitId("1122334455667722".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_semantic_conflict_nav",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/semantic-conflict.rs");
    let base = "start\nold-a\nsep-1\nold-conflict-1\nsep-2\nold-b\nsep-3\nold-conflict-2\nend\n";
    let ours = "start\nnew-a\nsep-1\nours-conflict-1\nsep-2\nold-b\nsep-3\nours-conflict-2\nend\n";
    let theirs =
        "start\nold-a\nsep-1\ntheirs-conflict-1\nsep-2\nnew-b\nsep-3\ntheirs-conflict-2\nend\n";
    let session = ConflictSession::from_stage_inputs(
        path.clone(),
        gitcomet_core::domain::FileConflictKind::BothModified,
        ConflictPayload::Text(base.into()),
        ConflictPayload::Text(ours.into()),
        ConflictPayload::Text(theirs.into()),
    );
    let current = session
        .marker_projection_text()
        .expect("plan-backed session marker projection")
        .to_string();

    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    set_test_conflict_status(&mut repo, path.clone(), DiffArea::Unstaged);
    set_test_conflict_file(&mut repo, path.clone(), base, ours, theirs, current);
    repo.conflict_state.conflict_file_load_mode = gitcomet_state::model::ConflictFileLoadMode::Full;
    repo.conflict_state.conflict_session = Some(session);
    repo.conflict_state.conflict_rev = 1;

    apply_state(cx, &view, app_state_with_active_repo(repo));
    wait_for_main_pane_condition(
        cx,
        &view,
        "semantic conflict targets",
        |pane| {
            pane.conflict_resolver.path.as_deref() == Some(path.as_path())
                && pane.conflict_resolver.nav_targets.len() == 4
                && pane.conflict_resolver.active_conflict == Some(0)
                && pane
                    .conflict_resolver
                    .nav_anchor
                    .is_some_and(|anchor| anchor.order_hint == 1)
        },
        |pane| {
            format!(
                "path={:?} targets={:?} anchor={:?} active={:?}",
                pane.conflict_resolver.path,
                pane.conflict_resolver.nav_targets,
                pane.conflict_resolver.nav_anchor,
                pane.conflict_resolver.active_conflict,
            )
        },
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                assert!(pane.conflict_has_prev_delta());
                assert!(pane.conflict_has_next_delta());
                pane.conflict_jump_first(cx);
            });
        });
    });
    let (anchor, active, can_prev_conflict, can_next_conflict, can_first) =
        cx.update(|_window, app| {
            let pane = view.read(app).diff_renderer.read(app);
            (
                pane.conflict_resolver.nav_anchor,
                pane.conflict_resolver.active_conflict,
                pane.conflict_has_prev(),
                pane.conflict_has_next(),
                pane.conflict_has_prev_delta(),
            )
        });
    assert_eq!(anchor.unwrap().order_hint, 0);
    assert_eq!(active, None, "automatic deltas have no marker block");
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        let (has_base, selected) = pane
            .conflict_resolver_active_pick_state()
            .expect("the semantic automatic delta remains actionable");
        assert!(has_base);
        assert!(selected.contains(&crate::view::conflict_resolver::ConflictChoice::Ours));
    });

    // Ctrl+3 reaches the semantic plan block even though navigation left no
    // displayed marker selected. KDiff3-style source picks toggle, so the
    // automatic local selection becomes an ordered Local+Remote selection.
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_detached_window_focus(cx);
    cx.simulate_keystrokes("ctrl-3");
    wait_for_main_pane_condition(
        cx,
        &view,
        "automatic delta Ctrl+3 override",
        |pane| {
            pane.conflict_resolver_active_pick_state()
                .is_some_and(|(_, selected)| {
                    selected.contains(&crate::view::conflict_resolver::ConflictChoice::Ours)
                        && selected
                            .contains(&crate::view::conflict_resolver::ConflictChoice::Theirs)
                })
        },
        |pane| {
            format!(
                "active pick state={:?}",
                pane.conflict_resolver_active_pick_state()
            )
        },
    );
    assert!(!can_prev_conflict);
    assert!(can_next_conflict);
    assert!(!can_first);

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.conflict_jump_next(cx);
            });
        });
    });
    assert_eq!(active_conflict_ix(cx, &view), 0);
    assert_eq!(conflict_navigation_anchor(cx, &view), Some(1));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.diff_renderer.update(cx, |pane, cx| {
                pane.conflict_jump_last(cx);
            });
        });
    });
    assert_eq!(active_conflict_ix(cx, &view), 1);
    assert_eq!(conflict_navigation_anchor(cx, &view), Some(3));
    cx.update(|_window, app| {
        let pane = view.read(app).diff_renderer.read(app);
        assert!(pane.conflict_has_prev_delta());
        assert!(!pane.conflict_has_next_delta());
    });

    // A block click resets the semantic anchor before subsequent F2/F3/F7
    // traversal, even when another target was selected previously.
    let diff_renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.conflict_resolver_select_conflict(0, cx);
            pane.conflict_resolver_toggle_collapse_context(cx);
            pane.conflict_resolver_toggle_hide_resolved(cx);
            let next_mode = match pane.conflict_resolver.view_mode {
                ConflictResolverViewMode::ThreeWay => ConflictResolverViewMode::TwoWayDiff,
                ConflictResolverViewMode::TwoWayDiff => ConflictResolverViewMode::ThreeWay,
            };
            pane.conflict_resolver_set_view_mode(next_mode, cx);
        });
    });
    assert_eq!(active_conflict_ix(cx, &view), 0);
    assert_eq!(
        conflict_navigation_anchor(cx, &view),
        Some(1),
        "view mode, context folding, and hide-resolved rebuilds preserve the anchor"
    );

    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_detached_window_focus(cx);
    cx.simulate_keystrokes("f7");
    draw_and_drain_test_window(cx);
    assert_eq!(
        active_conflict_ix(cx, &view),
        1,
        "detached-focus navigation continues from the clicked semantic target"
    );
    assert_eq!(conflict_navigation_anchor(cx, &view), Some(3));

    // Resolving the last conflict keeps the existing wrap-around auto-advance
    // behavior, but the destination is selected through the semantic target
    // list (and therefore skips both automatic deltas).
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.conflict_resolver_pick_active_conflict(
                crate::view::conflict_resolver::ConflictChoice::Ours,
                cx,
            );
        });
    });
    assert_eq!(
        active_conflict_ix(cx, &view),
        0,
        "auto-advance wraps from the last resolved conflict to the first unresolved conflict"
    );
    assert_eq!(conflict_navigation_anchor(cx, &view), Some(1));

    // Ctrl+Shift+3 is Choose C Everywhere, not "all unresolved conflicts".
    // It must replace both original conflicts and both automatic deltas.
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.conflict_resolver_set_view_mode(ConflictResolverViewMode::ThreeWay, cx);
        });
    });
    cx.simulate_keystrokes("ctrl-shift-3");
    // The bulk choice lands in the store, and this harness seeds the view's
    // state directly rather than wiring the store through to it, so assert
    // where the reducer actually writes.
    let delta_selections = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let snapshot = view.read(app).store.snapshot();
            snapshot
                .repos
                .iter()
                .find_map(|repo| repo.conflict_state.conflict_session.as_ref())
                .and_then(|session| session.merge_plan.as_ref())
                .map(|plan| {
                    plan.blocks
                        .iter()
                        .filter(|block| block.is_delta)
                        .map(|block| block.selection.as_slice().to_vec())
                        .collect::<Vec<_>>()
                })
        })
    };
    wait_until(cx, "Choose C Everywhere", |cx| {
        delta_selections(cx).is_some_and(|blocks| {
            !blocks.is_empty()
                && blocks
                    .iter()
                    .all(|selection| selection.as_slice() == [gitcomet_core::merge::MergeSource::C])
        })
    });
}

#[gpui::test]
fn diff_editor_staging_context_menu_restores_diff_panel_focus_for_f4(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70560);
    let commit_id = CommitId("abcdef0011223344".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_diff_editor_stage_focus",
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
    focus_diff_panel(cx, &view);
    open_popover_for_test(
        cx,
        &view,
        PopoverKind::DiffEditorMenu {
            context_actions: Vec::new(),
            repo_id: Some(repo_id),
            area: DiffArea::Unstaged,
            path: Some(first.clone()),
            hunk_patch: Some("diff --git a/src/first.rs b/src/first.rs\n".into()),
            hunks_count: 1,
            lines_patch: Some("diff --git a/src/first.rs b/src/first.rs\n".into()),
            discard_lines_patch: None,
            lines_count: 1,
            copy_text: None,
            copy_target: None,
        },
    );

    assert!(
        popover_is_open(cx, &view),
        "expected the diff editor context menu to open"
    );
    assert!(
        !diff_panel_is_focused(cx, &view),
        "expected the diff editor context menu to take focus"
    );

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_activate_action(
                    ContextMenuAction::ApplyIndexPatch {
                        repo_id,
                        patch: "diff --git a/src/first.rs b/src/first.rs\n".into(),
                        reverse: false,
                    },
                    window,
                    cx,
                );
            });
        });
        let _ = window.draw(app);
    });
    draw_and_drain_test_window(cx);

    assert!(
        !popover_is_open(cx, &view),
        "expected staging from the diff editor context menu to close the menu"
    );
    assert!(
        diff_panel_is_focused(cx, &view),
        "expected staging from the diff editor context menu to restore diff-panel focus"
    );

    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected F4 to navigate immediately after staging from the diff editor context menu"
    );
}

#[gpui::test]
fn space_asks_before_staging_a_file_with_conflict_markers(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70613);
    let commit_id = CommitId("abcdef00112233dd".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_stage_conflict_markers",
        std::process::id()
    ));
    let conflicted = std::path::PathBuf::from("conflicted.rs");
    std::fs::create_dir_all(&workdir).unwrap();
    // Multi-megabyte, with the conflict spanning nearly the whole file: sizing a
    // file out of the scan used to skip the warning entirely.
    let mut content = String::from("a\n<<<<<<< HEAD\n");
    for i in 0..120_000 {
        content.push_str(&format!("ours {i}\n"));
    }
    content.push_str("=======\n");
    for i in 0..120_000 {
        content.push_str(&format!("theirs {i}\n"));
    }
    content.push_str(">>>>>>> other\nb\n");
    assert!(content.len() > 2 * 1024 * 1024);
    std::fs::write(workdir.join(&conflicted), &content).unwrap();

    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&conflicted),
        &conflicted,
    );
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: conflicted.clone(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: Some(gitcomet_core::domain::FileConflictKind::BothModified),
                submodule: None,
            }]),
        }
        .into(),
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("space");
    draw_and_drain_test_window(cx);

    let kind =
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
    assert!(
        matches!(
            kind,
            Some(PopoverKind::StageConflictMarkersConfirm { ref unresolved, .. })
                if unresolved == &vec![conflicted.clone()]
        ),
        "expected the unresolved-conflict confirmation, got {kind:?}"
    );

    // The stage itself must wait for the user's answer.
    assert!(
        cx.update(|_window, app| {
            let snapshot = view.read(app).store.snapshot();
            snapshot
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .is_some_and(|repo| repo.local_actions_in_flight == 0)
        }),
        "nothing may be staged until the confirmation is answered"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

#[gpui::test]
fn space_stages_a_resolved_conflict_without_asking(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70614);
    let commit_id = CommitId("abcdef00112233ee".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_stage_resolved_conflict",
        std::process::id()
    ));
    let resolved = std::path::PathBuf::from("resolved.rs");
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::write(workdir.join(&resolved), "a\nours\nb\n").unwrap();

    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&resolved),
        &resolved,
    );
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: resolved.clone(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: Some(gitcomet_core::domain::FileConflictKind::BothModified),
                submodule: None,
            }]),
        }
        .into(),
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("space");
    draw_and_drain_test_window(cx);

    assert!(
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app))
            .is_none(),
        "a conflict whose markers are gone must stage without a prompt"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

#[gpui::test]
fn space_keeps_the_diff_when_the_selected_files_cannot_be_staged(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70612);
    let commit_id = CommitId("abcdef00112233cc".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_space_multi_select",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let third = std::path::PathBuf::from("src/third.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second.clone(), third.clone()],
        &first,
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));

    // Stands in for ctrl-clicking the first two rows.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.status_multi_selection.insert(
                    repo_id,
                    StatusMultiSelection {
                        unstaged: vec![first.clone(), second.clone()],
                        unstaged_anchor: Some(first.clone()),
                        ..Default::default()
                    },
                );
                cx.notify();
            });
        });
    });

    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("space");
    draw_and_drain_test_window(cx);

    assert!(
        cx.update(|_window, app| {
            !view
                .read(app)
                .details_pane
                .read(app)
                .status_multi_selection
                .contains_key(&repo_id)
        }),
        "staging the selection must consume it"
    );

    // This fixture has no repository handle, so staging fails. Consuming the
    // selection must not close the diff or advance it to another file.
    wait_until(cx, "the staging failure", |cx| {
        cx.update(|_window, app| {
            let snapshot = view.read(app).store.snapshot();
            snapshot
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .is_some_and(|repo| {
                    repo.local_actions_in_flight == 0 && repo.feedback.last_error.is_some()
                })
        })
    });
    sync_store_snapshot(cx, &view);
    assert_eq!(active_worktree_diff_target_path(cx, &view), Some(first));
}

/// Ctrl+S must resolve the multi-file selection before confirming, the way
/// space does. Confirming on the shown file first makes the dialog describe —
/// and then stage — one file out of a selection of three, leaving the rest
/// unstaged and the selection stranded.
#[gpui::test]
fn ctrl_s_confirms_for_the_whole_ctrl_selected_set(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70614);
    let commit_id = CommitId("abcdef00112233ee".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_ctrl_s_multi_select_conflict",
        std::process::id()
    ));
    let conflicted = std::path::PathBuf::from("conflicted.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let third = std::path::PathBuf::from("src/third.rs");
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::write(
        workdir.join(&conflicted),
        "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nb\n",
    )
    .unwrap();

    // The conflicted file is the one the diff pane is showing, so the buggy
    // order confirms on it alone.
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[conflicted.clone(), second.clone(), third.clone()],
        &conflicted,
    );
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![]),
            unstaged: std::sync::Arc::new(vec![
                gitcomet_core::domain::FileStatus {
                    path: conflicted.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: Some(gitcomet_core::domain::FileConflictKind::BothModified),
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: second.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
                gitcomet_core::domain::FileStatus {
                    path: third.clone(),
                    kind: gitcomet_core::domain::FileStatusKind::Modified,
                    conflict: None,
                    submodule: None,
                },
            ]),
        }
        .into(),
    );

    apply_state(cx, &view, app_state_with_active_repo(repo));

    // Stands in for ctrl-clicking all three rows.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.status_multi_selection.insert(
                    repo_id,
                    StatusMultiSelection {
                        unstaged: vec![conflicted.clone(), second.clone(), third.clone()],
                        unstaged_anchor: Some(conflicted.clone()),
                        ..Default::default()
                    },
                );
                cx.notify();
            });
        });
    });

    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);
    cx.simulate_keystrokes("ctrl-s");
    draw_and_drain_test_window(cx);

    let kind =
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app));
    let Some(PopoverKind::StageConflictMarkersConfirm {
        paths, unresolved, ..
    }) = kind
    else {
        panic!("expected the unresolved-conflict confirmation, got {kind:?}");
    };
    assert_eq!(
        paths,
        vec![conflicted.clone(), second.clone(), third.clone()],
        "going ahead must stage the whole selection, not just the shown file"
    );
    assert_eq!(
        unresolved,
        vec![conflicted.clone()],
        "only the file with markers left in it is unresolved"
    );

    // The dialog is still up, and the selection it describes is still the user's:
    // resolving the paths must not have consumed it.
    assert_eq!(
        ctrl_selected_unstaged_paths(cx, &view, repo_id),
        vec![conflicted.clone(), second.clone(), third.clone()],
        "the selection must survive while the confirmation is undecided"
    );

    // Cancelling stages nothing and costs the user nothing: dismissing the
    // dialog is the whole of what "Cancel" does.
    cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });
    draw_and_drain_test_window(cx);
    assert!(
        cx.update(|_window, app| crate::view::test_support::popover_kind(view.read(app), app))
            .is_none(),
        "the confirmation must be gone"
    );
    assert_eq!(
        ctrl_selected_unstaged_paths(cx, &view, repo_id),
        vec![conflicted.clone(), second.clone(), third.clone()],
        "cancelling must leave the selection exactly as the user built it"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

/// The paths currently ctrl-selected in the unstaged list.
fn ctrl_selected_unstaged_paths(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::super::GitCometView>,
    repo_id: RepoId,
) -> Vec<std::path::PathBuf> {
    cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .status_multi_selection
            .get(&repo_id)
            .map(|selection| selection.unstaged.clone())
            .unwrap_or_default()
    })
}

#[gpui::test]
fn detached_window_focus_space_stages_and_advances_diff(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70564);
    let commit_id = CommitId("abcdef0011223388".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_detached_focus_space",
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
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_detached_window_focus(cx);

    cx.simulate_keystrokes("space");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(
        active_worktree_diff_target_path(cx, &view),
        Some(second),
        "expected Space from detached focus to stage the active file and advance the diff target"
    );
}

#[gpui::test]
fn detached_window_focus_conflict_quick_pick_uses_global_diff_shortcut_fallback(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70565);
    let commit_id = CommitId("abcdef0011223399".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_detached_focus_conflict_pick",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/conflicted.rs");
    let repo = simple_conflict_repo(repo_id, &workdir, &commit_id, path.as_path());

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_and_global_diff_fallback_for_test(cx);
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver state for detached-focus quick pick",
        |pane| {
            pane.conflict_resolver.path.as_deref() == Some(path.as_path())
                && pane
                    .conflict_resolver
                    .resolved_outline
                    .markers
                    .iter()
                    .flatten()
                    .map(|marker| marker.conflict_ix)
                    .max()
                    .is_some_and(|ix| ix >= 1)
        },
        |pane| {
            format!(
                "path={:?} markers={} active_conflict={:?}",
                pane.conflict_resolver.path.clone(),
                pane.conflict_resolver.resolved_outline.markers.len(),
                pane.conflict_resolver.active_conflict,
            )
        },
    );

    focus_detached_window_focus(cx);
    cx.simulate_keystrokes("b");
    draw_and_drain_test_window(cx);

    assert_eq!(
        active_conflict_ix(cx, &view),
        1,
        "expected conflict quick-pick key from detached focus to pick the first conflict and advance"
    );
}

#[gpui::test]
fn conflict_resolver_ignores_plain_file_step_keys(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70578);
    let commit_id = CommitId("abcdef0011223395".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_conflict_plain_step_keys",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/a_conflicted.rs");
    let second = std::path::PathBuf::from("src/b_conflicted.rs");
    let mut repo = simple_conflict_repo(repo_id, &workdir, &commit_id, first.as_path());
    let status = |path: &std::path::Path| gitcomet_core::domain::FileStatus {
        path: path.to_path_buf(),
        kind: gitcomet_core::domain::FileStatusKind::Conflicted,
        conflict: Some(gitcomet_core::domain::FileConflictKind::BothModified),
        submodule: None,
    };
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![]),
            unstaged: Arc::new(vec![status(&first), status(&second)]),
        }
        .into(),
    );
    repo.status_rev = repo.status_rev.wrapping_add(1);
    repo.diff_state.diff_target = Some(DiffTarget::working_tree(first.clone(), DiffArea::Unstaged));

    apply_state(cx, &view, app_state_with_active_repo(repo));
    bind_app_keys_for_test(cx);
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver for the plain step keys",
        |pane| pane.conflict_resolver.path.as_deref() == Some(first.as_path()),
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    focus_diff_panel(cx, &view);

    let target_path = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_state
                .diff_target
                .as_ref()
                .and_then(|target| match target {
                    DiffTarget::WorkingTree { path, .. } => Some(path.clone()),
                    _ => None,
                })
        })
    };
    for key in ["down", "end"] {
        cx.simulate_keystrokes(key);
        draw_and_drain_test_window(cx);
        assert_eq!(
            target_path(cx),
            Some(first.clone()),
            "`{key}` must not move"
        );
    }

    // The file list can deliberately choose another conflicted file.
    cx.update(|window, app| {
        let focus = view
            .read(app)
            .details_pane
            .read(app)
            .status_section_focus_handle(StatusSection::CombinedUnstaged)
            .clone();
        window.focus(&focus, app);
        let _ = window.draw(app);
    });
    cx.simulate_keystrokes("down");
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);
    cx.simulate_keystrokes("up");
    wait_until_store_diff_target_path(cx, &view, first.as_path());
    sync_store_snapshot(cx, &view);
    cx.simulate_keystrokes("f4");
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
}

/// The bottom bar's Stage is Space by another route: it stages the shown file
/// and opens the next one in its section, then hands focus back to the diff
/// so the next Space carries on.
#[gpui::test]
fn the_bar_stage_button_stages_and_advances_like_space(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70565);
    let commit_id = CommitId("abcdef0011223389".into());
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_ui_test_{}_bar_stage", std::process::id()));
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
    draw_and_drain_test_window(cx);

    assert_eq!(diff_bar_stage_label(cx, &view).as_deref(), Some("Stage"));
    assert_eq!(
        diff_bar_position(cx, &view).as_deref(),
        Some("1 of 2 files")
    );
    let button = cx
        .debug_bounds("diff_bar_stage")
        .expect("a working-tree file offers Stage");
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    wait_until_store_diff_target_path(cx, &view, second.as_path());
    sync_store_snapshot(cx, &view);

    assert_eq!(active_worktree_diff_target_path(cx, &view), Some(second));
    assert!(
        cx.update(|window, app| {
            let diff_renderer = view.read(app).diff_renderer.clone();
            diff_renderer
                .read(app)
                .diff_panel_focus_handle
                .is_focused(window)
        }),
        "the click hands focus back to the diff"
    );
}

/// A staged file offers Unstage.
#[gpui::test]
fn the_bar_offers_unstage_for_a_staged_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70566);
    let commit_id = CommitId("abcdef001122338a".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bar_unstage",
        std::process::id()
    ));
    let staged = std::path::PathBuf::from("src/staged.rs");
    let mut repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        std::slice::from_ref(&staged),
        &staged,
    );
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                path: staged.clone(),
                kind: gitcomet_core::domain::FileStatusKind::Modified,
                conflict: None,
                submodule: None,
            }]),
            unstaged: std::sync::Arc::new(vec![]),
        }
        .into(),
    );
    let target = DiffTarget::working_tree(staged, DiffArea::Staged);
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff = Loadable::Ready(simple_hunk_diff(target).into());
    repo.diff_state.diff_rev = 2;
    repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    assert_eq!(diff_bar_stage_label(cx, &view).as_deref(), Some("Unstage"));
    assert_eq!(diff_bar_position(cx, &view).as_deref(), Some("1 of 1 file"));
}

/// With several rows selected, the button names how many it takes, and a
/// click consumes the selection the way Space does.
#[gpui::test]
fn the_bar_stage_button_takes_the_selected_files(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });

    let repo_id = RepoId(70567);
    let commit_id = CommitId("abcdef001122338b".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bar_stage_selection",
        std::process::id()
    ));
    let first = std::path::PathBuf::from("src/first.rs");
    let second = std::path::PathBuf::from("src/second.rs");
    let third = std::path::PathBuf::from("src/third.rs");
    let repo = simple_worktree_repo(
        repo_id,
        &workdir,
        &commit_id,
        &[first.clone(), second.clone(), third],
        &first,
    );
    apply_state(cx, &view, app_state_with_active_repo(repo));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, cx| {
                pane.status_multi_selection.insert(
                    repo_id,
                    StatusMultiSelection {
                        unstaged: vec![first.clone(), second.clone()],
                        unstaged_anchor: Some(first.clone()),
                        ..Default::default()
                    },
                );
                cx.notify();
            });
        });
    });
    draw_and_drain_test_window(cx);

    assert_eq!(
        diff_bar_stage_label(cx, &view).as_deref(),
        Some("Stage (2)")
    );
    let button = cx.debug_bounds("diff_bar_stage").expect("the Stage button");
    cx.simulate_click(button.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.update(|_window, app| {
            !view
                .read(app)
                .details_pane
                .read(app)
                .status_multi_selection
                .contains_key(&repo_id)
        }),
        "staging the selection must consume it"
    );
}

/// A mergetool window's resolver saves from the bottom bar too, with Save &
/// close as its only save: it writes the merge for git and exits.
#[gpui::test]
fn a_mergetool_resolver_closes_from_the_bottom_bar(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70577);
    let commit_id = CommitId("abcdef0011223394".into());
    let workdir = crate::test_support::canonical_tempdir();
    let path = std::path::PathBuf::from("conflicted.rs");
    let mut repo = simple_conflict_repo(repo_id, workdir.path(), &commit_id, path.as_path());
    let Loadable::Ready(Some(file)) = &mut repo.conflict_state.conflict_file else {
        panic!("the fixture holds a conflict file");
    };
    std::fs::write(workdir.path().join(&path), file.current.as_deref().unwrap()).unwrap();
    file.capture_disk_version(workdir.path());
    apply_state(cx, &view, app_state_with_active_repo(repo));
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver for the mergetool bar",
        |pane| {
            pane.conflict_resolver.path.as_deref() == Some(path.as_path())
                && pane.conflict_resolver_conflict_count() == 2
        },
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    let exit_code = Arc::new(std::sync::atomic::AtomicI32::new(-1));
    let diff_renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.focused_mergetool_exit_code = Some(Arc::clone(&exit_code));
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);

    let bar = cx
        .debug_bounds("diff_bottom_bar")
        .expect("the mergetool window shows a bottom bar for its save");
    let close = cx
        .debug_bounds("conflict_save_close_frame")
        .expect("a framed Save & close");
    assert!(bar.contains(&close.center()), "{close:?} {bar:?}");
    assert!(cx.debug_bounds("conflict_save").is_none());
    assert!(cx.debug_bounds("conflict_save_stage").is_none());

    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            for ix in 0..2 {
                pane.conflict_resolver_pick_at(
                    ix,
                    crate::view::conflict_resolver::ConflictChoice::Ours,
                    cx,
                );
            }
        });
    });
    draw_and_drain_test_window(cx);
    let close = cx
        .debug_bounds("conflict_save_close")
        .expect("Save & close");
    cx.simulate_click(close.center(), Modifiers::default());
    wait_for_conflict_save(cx, &view);
    assert_eq!(
        exit_code.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "Save & close exits as a resolved merge"
    );
    assert_eq!(
        std::fs::read_to_string(workdir.path().join(&path)).unwrap(),
        "context before\nours one\nmiddle context\nours two\n"
    );
}

#[gpui::test]
fn a_mergetool_write_failure_keeps_the_editor_and_allows_retry(cx: &mut gpui::TestAppContext) {
    use std::sync::atomic::{AtomicI32, Ordering};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70579);
    let workdir = crate::test_support::canonical_tempdir();
    let path = std::path::Path::new("nested/a.txt");
    let target = workdir.path().join(path);
    let parked = workdir.path().join("parked");
    let sibling = workdir.path().join("a.txt");
    std::fs::create_dir(target.parent().unwrap()).unwrap();
    std::fs::write(&sibling, b"other conflict").unwrap();
    let mut repo = simple_conflict_repo(
        repo_id,
        workdir.path(),
        &CommitId("abcdef0011223396".into()),
        path,
    );
    let Loadable::Ready(Some(file)) = &mut repo.conflict_state.conflict_file else {
        panic!("missing conflict");
    };
    std::fs::write(&target, file.current.as_deref().unwrap()).unwrap();
    file.capture_disk_version(workdir.path());
    apply_state(cx, &view, app_state_with_active_repo(repo));
    wait_for_main_pane_condition(
        cx,
        &view,
        "loaded conflict",
        |pane| pane.conflict_resolver_conflict_count() == 2,
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    let exit_code = Arc::new(AtomicI32::new(-1));
    let renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.focused_mergetool_exit_code = Some(exit_code.clone());
            for ix in 0..2 {
                pane.conflict_resolver_pick_at(
                    ix,
                    crate::view::conflict_resolver::ConflictChoice::Ours,
                    cx,
                );
            }
        })
    });
    draw_and_drain_test_window(cx);
    std::fs::rename(&target, &parked).unwrap();
    std::fs::create_dir(&target).unwrap();
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.focused_mergetool_save_and_exit(repo_id, path.to_owned(), cx);
        })
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(exit_code.load(Ordering::SeqCst), 2);
    draw_and_drain_test_window(cx);
    let copy = workdir.path().join("export.txt");
    std::fs::write(&copy, b"previous export").unwrap();
    let save_as = cx.debug_bounds("conflict_save_as").expect("Save As");
    cx.simulate_click(save_as.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert!(pane.conflict_save_pending());
            pane.focused_mergetool_delete_and_exit(repo_id, path, cx);
            pane.clear_diff_selection_or_exit(repo_id, cx);
            assert!(pane.conflict_save_pending());
        });
    });
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    wait_for_conflict_save(cx, &view);
    assert_eq!(exit_code.load(Ordering::SeqCst), 2);
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        b"context before\nours one\nmiddle context\nours two\n"
    );
    draw_and_drain_test_window(cx);
    let retry = cx.debug_bounds("conflict_save_retry").expect("Retry");
    assert!(target.is_dir());
    assert_eq!(std::fs::read(&sibling).unwrap(), b"other conflict");
    std::fs::remove_dir(&target).unwrap();
    std::fs::rename(&parked, &target).unwrap();
    cx.simulate_click(retry.center(), Modifiers::default());
    wait_for_conflict_save(cx, &view);
    assert_eq!(exit_code.load(Ordering::SeqCst), 0);
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"context before\nours one\nmiddle context\nours two\n"
    );
    assert_eq!(std::fs::read(&sibling).unwrap(), b"other conflict");
}

/// Taking a whole side in a mergetool window writes the file as Git's checkout
/// of that side would: here with the CRLF `eol=crlf` gives it, which the
/// side's blob in the index does not have, and on Unix through a filter.
#[gpui::test]
fn a_mergetool_side_is_written_as_git_checks_it_out(cx: &mut gpui::TestAppContext) {
    use crate::test_support::git;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let workdir = crate::test_support::canonical_tempdir();
    let root = workdir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "GitComet"]);
    git(root, &["config", "user.email", "gitcomet@example.com"]);
    git(root, &["config", "core.autocrlf", "false"]);
    let mut attributes = String::from("notes.txt text eol=crlf\n");
    let mut cases = vec![("notes.txt", "ours\r\n")];
    // The filter is `tr`, which a Windows runner need not have.
    if cfg!(unix) {
        for (key, value) in [
            ("filter.rot13.clean", "tr A-Za-z N-ZA-Mn-za-m"),
            ("filter.rot13.smudge", "tr A-Za-z N-ZA-Mn-za-m"),
        ] {
            git(root, &["config", key, value]);
        }
        std::fs::create_dir(root.join("nested")).unwrap();
        attributes.push_str("nested/secret.txt filter=rot13\n");
        cases.push(("nested/secret.txt", "ours\n"));
    }
    std::fs::write(root.join(".gitattributes"), attributes).unwrap();
    let commit = |side: &str| {
        std::fs::write(root.join("notes.txt"), format!("{side}\r\n")).unwrap();
        if cfg!(unix) {
            std::fs::write(root.join("secret.txt"), format!("root {side}\n")).unwrap();
            std::fs::write(root.join("nested/secret.txt"), format!("{side}\n")).unwrap();
        }
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", side]);
    };
    commit("base");
    git(root, &["checkout", "-qb", "theirs"]);
    commit("theirs");
    git(root, &["checkout", "-q", "main"]);
    commit("ours");
    let merged = gitcomet_core::test_support::git_fixture::git_command()
        .arg("-C")
        .arg(root)
        .args(["merge", "-q", "theirs"])
        .output()
        .unwrap();
    assert!(!merged.status.success(), "the merge conflicts");

    let repo_id = RepoId(70578);
    let commit_id = CommitId("abcdef0011223395".into());
    let diff_renderer = crate::view::test_support::diff_renderer(cx, &view);
    for (path, checked_out) in cases {
        let filtered = path == "nested/secret.txt";
        let original = std::fs::read(root.join(path)).unwrap();
        let other = filtered.then(|| std::fs::read(root.join("secret.txt")).unwrap());
        if filtered {
            git(root, &["config", "filter.rot13.required", "true"]);
            git(root, &["config", "filter.rot13.smudge", "false"]);
        }
        let mut repo = simple_conflict_repo(repo_id, root, &commit_id, std::path::Path::new(path));
        let Loadable::Ready(Some(file)) = &mut repo.conflict_state.conflict_file else {
            panic!("missing conflict")
        };
        let ours = git(root, &["cat-file", "blob", &format!(":2:{path}")]);
        file.ours_bytes = None;
        file.ours = Some(String::from_utf8(ours.clone()).unwrap().into());
        file.current_bytes = Some(original.clone().into());
        file.capture_disk_version(root);
        apply_state(cx, &view, app_state_with_active_repo(repo));
        let exit_code = Arc::new(std::sync::atomic::AtomicI32::new(-1));
        cx.update(|_window, app| {
            diff_renderer.update(app, |pane, cx| {
                pane.view_mode = GitCometViewMode::FocusedMergetool;
                pane.focused_mergetool_exit_code = Some(Arc::clone(&exit_code));
                pane.focused_mergetool_write_side_and_exit(
                    repo_id,
                    std::path::Path::new(path),
                    ThreeWayColumn::Ours,
                    cx,
                );
            });
        });
        wait_for_conflict_save(cx, &view);
        if let Some(other) = other {
            assert_eq!(exit_code.load(std::sync::atomic::Ordering::SeqCst), 2);
            assert_eq!(std::fs::read(root.join(path)).unwrap(), original);
            assert_eq!(std::fs::read(root.join("secret.txt")).unwrap(), other);
            git(root, &["read-tree", "theirs"]);
            git(root, &["read-tree", "-i", "-m", "HEAD~1", "theirs", "HEAD"]);
            assert_ne!(
                git(root, &["cat-file", "blob", &format!(":2:{path}")]),
                ours
            );
            assert_eq!(std::fs::read(root.join(path)).unwrap(), original);
            git(
                root,
                &["config", "filter.rot13.smudge", "tr A-Za-z N-ZA-Mn-za-m"],
            );
            cx.update(|_, app| {
                diff_renderer.update(app, |pane, cx| pane.export_focused_save(cx));
            });
            let copy = root.join("export.txt");
            cx.simulate_new_path_selection(|_| Some(copy.clone()));
            wait_for_conflict_save(cx, &view);
            assert_eq!(std::fs::read_to_string(copy).unwrap(), checked_out);
            assert_eq!(std::fs::read(root.join(path)).unwrap(), original);
            assert_eq!(exit_code.load(std::sync::atomic::Ordering::SeqCst), 2);
            cx.update(|_, app| {
                diff_renderer.update(app, |pane, cx| {
                    assert_eq!(pane.focused_retry_available(), Some(true));
                    pane.retry_focused_save(cx);
                })
            });
            wait_for_conflict_save(cx, &view);
            assert_eq!(std::fs::read(root.join("secret.txt")).unwrap(), other);
        }
        assert_eq!(
            exit_code.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "{path}: taking ours exits as a resolved merge"
        );
        assert_eq!(
            std::fs::read_to_string(root.join(path)).unwrap(),
            checked_out,
            "{path}: written as `git checkout --ours` writes it"
        );
    }
}

/// While the conflict file loads the resolver output is empty, so the bar
/// offers no save that would write it over the file; the saves come with it.
#[gpui::test]
fn the_bar_offers_no_save_while_the_conflict_loads(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70572);
    let commit_id = CommitId("abcdef0011223390".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bar_save_while_loading",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/conflicted.rs");
    let mut loaded = simple_conflict_repo(repo_id, &workdir, &commit_id, path.as_path());
    let mut loading = loaded.clone();
    loading.conflict_state.conflict_file = Loadable::Loading;
    loading.conflict_state.conflict_session = None;
    loaded.conflict_state.conflict_rev += 1;
    apply_state(cx, &view, app_state_with_active_repo(loading));
    for _ in 0..3 {
        draw_and_drain_test_window(cx);
    }
    assert!(cx.debug_bounds("diff_bottom_bar").is_some());
    assert!(cx.debug_bounds("conflict_save").is_none());
    assert!(cx.debug_bounds("conflict_save_stage").is_none());

    apply_state(cx, &view, app_state_with_active_repo(loaded));
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver loaded",
        |pane| pane.conflict_resolver.path.as_deref() == Some(path.as_path()),
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("conflict_save_stage").is_some());
}

/// Conflict markers typed back into a resolved output refuse the save, so
/// the bar shows Save & stage disabled, not live with a click that is refused.
#[gpui::test]
fn markers_left_in_the_output_disable_the_bar_saves(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70573);
    let commit_id = CommitId("abcdef0011223391".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bar_save_markers",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("src/conflicted.rs");
    let repo = simple_conflict_repo(repo_id, &workdir, &commit_id, path.as_path());
    apply_state(cx, &view, app_state_with_active_repo(repo));
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver with both conflicts",
        |pane| {
            pane.conflict_resolver.path.as_deref() == Some(path.as_path())
                && pane.conflict_resolver_conflict_count() == 2
        },
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    let diff_renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            for ix in 0..2 {
                pane.conflict_resolver_pick_at(
                    ix,
                    crate::view::conflict_resolver::ConflictChoice::Ours,
                    cx,
                );
            }
        });
    });
    draw_and_drain_test_window(cx);
    let raised = cx.update(|_window, app| diff_renderer.read(app).theme.colors.surface.raised);
    let disabled = cx.update(|_window, app| diff_renderer.read(app).theme.disabled_color(raised));
    let fills = |cx: &mut gpui::VisualTestContext| {
        gitcomet_ui_kit::test_support::painted_fills_inside(cx, "conflict_save_stage_frame")
    };
    let has = |fills: &[gpui::Rgba], color| {
        fills
            .iter()
            .any(|fill| gitcomet_ui_kit::test_support::color_close(*fill, color))
    };
    let resolved = fills(cx);
    assert!(
        has(&resolved, raised),
        "every conflict picked: {resolved:?}"
    );

    cx.update(|_window, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.conflict_resolver_input.update(cx, |input, cx| {
                let end = input.text().len();
                input.replace_utf8_range(
                    end..end,
                    "<<<<<<< ours\nmine\n=======\nyours\n>>>>>>> theirs\n",
                    cx,
                );
            });
        });
    });
    draw_and_drain_test_window(cx);
    let with_markers = fills(cx);
    assert!(has(&with_markers, disabled), "{with_markers:?}");
    assert!(!has(&with_markers, raised), "{with_markers:?}");
}

/// A conflicted file opened read-only, as from the file browser, or in the
/// editor shows that view, so the header carries none of the resolver's controls.
#[gpui::test]
fn a_read_only_view_of_a_conflicted_file_has_no_resolver_header(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70575);
    let commit_id = CommitId("abcdef0011223392".into());
    let directory = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("conflicted.rs");
    std::fs::write(directory.path().join(&path), "contents\n").unwrap();
    let repo = |content_preview, edit_mode| {
        let mut repo = simple_conflict_repo(repo_id, directory.path(), &commit_id, &path);
        repo.diff_state.content_preview = content_preview;
        repo.diff_state.edit_mode = edit_mode;
        repo
    };

    apply_state(cx, &view, app_state_with_active_repo(repo(false, false)));
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver",
        |pane| pane.conflict_resolver.path.as_deref() == Some(path.as_path()),
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("conflict_last").is_some());
    assert!(cx.debug_bounds("mergetool_settings_menu").is_some());

    for (content_preview, edit_mode) in [(true, false), (true, true)] {
        apply_state(
            cx,
            &view,
            app_state_with_active_repo(repo(content_preview, edit_mode)),
        );
        for _ in 0..3 {
            draw_and_drain_test_window(cx);
        }
        assert!(
            cx.debug_bounds("conflict_last").is_none(),
            "editing: {edit_mode}"
        );
        assert!(
            cx.debug_bounds("mergetool_settings_menu").is_none(),
            "editing: {edit_mode}"
        );
        assert!(
            cx.debug_bounds("diff_action_menu").is_some(),
            "editing: {edit_mode}"
        );
    }
}

/// Keys follow the view on screen: the merge tool keeps the editor off and
/// steps conflicts, and a read-only view of the same file edits on Alt+E, as
/// its header's Edit offers, with no hidden conflicts to step.
#[gpui::test]
fn keys_on_a_read_only_view_of_a_conflicted_file_act_on_that_view(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70576);
    let commit_id = CommitId("abcdef0011223393".into());
    let directory = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("conflicted.rs");
    std::fs::write(directory.path().join(&path), "contents\n").unwrap();
    let repo = |content_preview| {
        let mut repo = simple_conflict_repo(repo_id, directory.path(), &commit_id, &path);
        repo.diff_state.content_preview = content_preview;
        repo
    };
    let diff_renderer = crate::view::test_support::diff_renderer(cx, &view);
    let press = |cx: &mut gpui::VisualTestContext, chord: &str| -> bool {
        let keystroke = gpui::Keystroke::parse(chord).expect("valid chord");
        cx.update(|window, app| {
            diff_renderer.update(app, |pane, cx| {
                pane.handle_diff_shortcut(&keystroke, window, cx)
            })
        })
    };

    apply_state(cx, &view, app_state_with_active_repo(repo(false)));
    wait_for_main_pane_condition(
        cx,
        &view,
        "conflict resolver with its conflicts",
        |pane| {
            pane.conflict_resolver.path.as_deref() == Some(path.as_path())
                && !pane.conflict_resolver.nav_targets.is_empty()
        },
        |pane| format!("path={:?}", pane.conflict_resolver.path),
    );
    assert!(!press(cx, "alt-e"), "the merge tool keeps the editor off");
    assert!(press(cx, "shift-f3"), "the merge tool steps its conflicts");

    apply_state(cx, &view, app_state_with_active_repo(repo(true)));
    for _ in 0..3 {
        draw_and_drain_test_window(cx);
    }
    assert!(
        !press(cx, "shift-f3"),
        "the preview has no conflicts to step"
    );
    assert!(
        press(cx, "alt-e"),
        "the preview edits, as its header offers"
    );
}

/// Editing owns the bottom-right action: staging must disappear for either area.
#[gpui::test]
fn edit_mode_hides_stage_and_unstage(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70569);
    let commit_id = CommitId("abcdef001122338d".into());
    let directory = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("file.rs");
    std::fs::write(directory.path().join(&path), "contents\n").unwrap();
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        for editing in [false, true, false] {
            let mut repo = simple_worktree_repo(
                repo_id,
                directory.path(),
                &commit_id,
                std::slice::from_ref(&path),
                &path,
            );
            let target = DiffTarget::working_tree(path.clone(), area);
            repo.diff_state.diff_target = Some(target.clone());
            repo.diff_state.diff = Loadable::Ready(simple_hunk_diff(target).into());
            repo.diff_state.edit_mode = editing;
            repo.diff_state.content_preview = editing;
            apply_state(cx, &view, app_state_with_active_repo(repo));
            draw_and_drain_test_window(cx);
            assert_eq!(
                cx.debug_bounds("diff_bar_stage").is_some(),
                !editing,
                "{area:?}, editing: {editing}"
            );
        }
    }
}

/// A file opened read-only, as from the file browser, is not a diff: no Stage
/// on the bar, and neither Space nor Ctrl+S stages it.
#[gpui::test]
fn a_read_only_file_view_offers_no_staging(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70570);
    let commit_id = CommitId("abcdef001122338e".into());
    let directory = tempfile::tempdir().unwrap();
    let first = std::path::PathBuf::from("first.rs");
    let second = std::path::PathBuf::from("second.rs");
    for path in [&first, &second] {
        std::fs::write(directory.path().join(path), "contents\n").unwrap();
    }
    let repo = |content_preview| {
        let mut repo = simple_worktree_repo(
            repo_id,
            directory.path(),
            &commit_id,
            &[first.clone(), second.clone()],
            &first,
        );
        repo.diff_state.content_preview = content_preview;
        repo
    };

    // The same file shown as a diff offers Stage.
    apply_state(cx, &view, app_state_with_active_repo(repo(false)));
    draw_and_drain_test_window(cx);
    assert_eq!(diff_bar_stage_label(cx, &view).as_deref(), Some("Stage"));

    apply_state(cx, &view, app_state_with_active_repo(repo(true)));
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("diff_bar_stage").is_none(),
        "the read-only view has nothing to stage"
    );

    bind_app_keys_and_global_diff_fallback_for_test(cx);
    focus_diff_panel(cx, &view);
    for keys in ["space", "ctrl-s"] {
        cx.simulate_keystrokes(keys);
        draw_and_drain_test_window(cx);
        crate::view::test_support::drain_store_worker(&view, cx);
        sync_store_snapshot(cx, &view);
        // Staging would have advanced to the next file.
        assert_eq!(
            active_worktree_diff_target_path(cx, &view),
            Some(first.clone()),
            "{keys} must not stage the read-only file"
        );
    }
}

#[gpui::test]
fn repeated_stage_scans_share_work_and_reopening_the_repository_drops_the_reply(
    cx: &mut gpui::TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("conflict.txt");
    std::fs::write(directory.path().join(&path), "resolved\n").unwrap();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(70619);
    let make_state = || {
        let mut repo =
            shortcut_fixture_repo(repo_id, directory.path(), &CommitId("3428abc".into()));
        set_test_conflict_status(&mut repo, path.clone(), DiffArea::Unstaged);
        app_state_with_active_repo(repo)
    };
    apply_state(cx, &view, make_state());
    let completions = std::rc::Rc::new(std::cell::Cell::new(0));
    let queue = |cx: &mut gpui::VisualTestContext, reopen_view: bool, reopen_store: bool| {
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                for _ in 0..2 {
                    let completed = completions.clone();
                    crate::view::conflict_markers::check(
                        this,
                        repo_id,
                        vec![path.clone()],
                        crate::view::conflict_markers::StageIntent::Command {
                            offer_confirmation: true,
                        },
                        window,
                        cx,
                        move |_, _, unresolved, _, _| {
                            assert!(matches!(
                                unresolved,
                                crate::view::conflict_markers::MarkerCheck::Clear(_)
                            ));
                            completed.set(completed.get() + 1);
                        },
                    );
                }
                if reopen_store {
                    this.store.replace_snapshot_for_test(make_state());
                }
                if reopen_view {
                    this.apply_state_snapshot(make_state(), cx);
                }
            });
        });
        cx.run_until_parked();
    };
    queue(cx, false, false);
    assert_eq!(completions.get(), 1);
    queue(cx, false, true);
    assert_eq!(completions.get(), 1);
    apply_state(cx, &view, make_state());
    queue(cx, true, false);
    assert_eq!(completions.get(), 1);
}

#[gpui::test]
fn escape_cancels_only_the_staging_scan_in_its_own_window(cx: &mut gpui::TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("conflict.txt");
    std::fs::write(
        directory.path().join(&path),
        "<<<<<<< ours\none\n=======\ntwo\n>>>>>>> theirs\n",
    )
    .unwrap();
    let repo_id = RepoId(70621);
    let mut repo = shortcut_fixture_repo(repo_id, directory.path(), &CommitId("4242abc".into()));
    set_test_conflict_status(&mut repo, path.clone(), DiffArea::Unstaged);
    let state = app_state_with_active_repo(repo);
    let open = |window: &mut Window, cx: &mut gpui::Context<GitCometView>| {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        GitCometView::new(store, events, None, window, cx)
    };
    let (first, first_cx) = cx.add_window_view(open);
    apply_state(first_cx, &first, state.clone());
    let first_window = first_cx.update(|window, _| window.window_handle());
    let (second, cx) = first_cx.add_window_view(open);
    apply_state(cx, &second, state);
    let queue = |owner: &gpui::Entity<GitCometView>, window: &mut Window, app: &mut gpui::App| {
        owner.update(app, |this, cx| {
            this.execute_command("stage-all", Some(window), cx)
        });
    };
    first_window
        .update(cx, |_, window, app| queue(&first, window, app))
        .unwrap();
    cx.update(|window, app| queue(&second, window, app));
    first_window
        .update(cx, |_, window, app| {
            window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), app);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(crate::view::test_support::popover_kind(first.read(app), app).is_none());
        assert!(matches!(crate::view::test_support::popover_kind(second.read(app), app),
            Some(PopoverKind::StageConflictMarkersConfirm { unresolved, .. }) if unresolved == [path]));
    });
}

#[gpui::test]
fn staging_rechecks_new_conflicts_and_retains_marker_warnings_while_status_loads(
    cx: &mut gpui::TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let first = std::path::PathBuf::from("first");
    let second = std::path::PathBuf::from("second");
    std::fs::write(directory.path().join(&first), "resolved\n").unwrap();
    std::fs::write(
        directory.path().join(&second),
        "<<<<<<< ours\none\n=======\ntwo\n>>>>>>> theirs\n",
    )
    .unwrap();
    let repo_id = RepoId(70622);
    let mut repo = shortcut_fixture_repo(repo_id, directory.path(), &CommitId("4242abc".into()));
    set_test_conflict_status(&mut repo, first.clone(), DiffArea::Unstaged);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    apply_state(cx, &view, app_state_with_active_repo(repo));
    let result = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            let observed = result.clone();
            crate::view::conflict_markers::check(
                this,
                repo_id,
                vec![first.clone(), second.clone()],
                crate::view::conflict_markers::StageIntent::Command {
                    offer_confirmation: true,
                },
                window,
                cx,
                move |_, _, unresolved, _, _| {
                    let crate::view::conflict_markers::MarkerCheck::Marked(paths) = unresolved
                    else {
                        panic!("expected a marker confirmation")
                    };
                    *observed.borrow_mut() = paths;
                },
            );
            let mut next = (*this.store.snapshot()).clone();
            set_test_conflict_status(&mut next.repos[0], second.clone(), DiffArea::Unstaged);
            this.store.replace_snapshot_for_test(Arc::new(next));
        });
    });
    cx.run_until_parked();
    assert_eq!(&*result.borrow(), std::slice::from_ref(&second));
    result.borrow_mut().clear();
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            let observed = result.clone();
            crate::view::conflict_markers::check(
                this,
                repo_id,
                vec![second.clone()],
                crate::view::conflict_markers::StageIntent::Command {
                    offer_confirmation: true,
                },
                window,
                cx,
                move |_, _, unresolved, _, _| {
                    let crate::view::conflict_markers::MarkerCheck::Marked(paths) = unresolved
                    else {
                        panic!("expected a marker confirmation")
                    };
                    *observed.borrow_mut() = paths;
                },
            );
            let mut next = (*this.store.snapshot()).clone();
            next.repos[0].worktree_status = Loadable::Loading;
            next.repos[0].status = Loadable::Loading;
            this.store.replace_snapshot_for_test(Arc::new(next));
        });
    });
    cx.run_until_parked();
    assert_eq!(&*result.borrow(), &[second]);
    result.borrow_mut().clear();
    std::fs::write(
        directory.path().join(&first),
        "<<<<<<< ours\none\n=======\ntwo\n>>>>>>> theirs\n",
    )
    .unwrap();
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            for attempt in 0..2 {
                let observed = result.clone();
                crate::view::conflict_markers::check(
                    this,
                    repo_id,
                    vec![first.clone()],
                    crate::view::conflict_markers::StageIntent::Command {
                        offer_confirmation: true,
                    },
                    window,
                    cx,
                    move |_, _, unresolved, _, _| {
                        let crate::view::conflict_markers::MarkerCheck::Marked(paths) = unresolved
                        else {
                            panic!("expected a marker confirmation")
                        };
                        assert_eq!(paths.len(), 1);
                        observed.borrow_mut().extend(paths);
                    },
                );
                if attempt == 0 {
                    this.apply_state_snapshot(this.store.snapshot(), cx);
                }
            }
        });
    });
    cx.run_until_parked();
    assert_eq!(&*result.borrow(), &[first]);
}

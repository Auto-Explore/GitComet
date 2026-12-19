use super::*;

#[gpui::test]
fn status_file_menu_uses_multi_selection_for_stage(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(3);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu",
        std::process::id()
    ));

    let a = std::path::PathBuf::from("a.txt");
    let b = std::path::PathBuf::from("b.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![
                        gitcomet_core::domain::FileStatus {
                            path: a.clone(),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            conflict: None,
                            submodule: None,
                        },
                        gitcomet_core::domain::FileStatus {
                            path: b.clone(),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            conflict: None,
                            submodule: None,
                        },
                    ]),
                }
                .into(),
            );

            this.state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.details_pane.update(cx, |pane, cx| {
                pane.status_multi_selection.insert(
                    repo_id,
                    StatusMultiSelection {
                        explicit_section: Some(StatusSection::CombinedUnstaged),
                        untracked: vec![],
                        untracked_anchor: None,
                        unstaged: vec![a.clone(), b.clone()],
                        unstaged_anchor: Some(a.clone()),
                        unstaged_anchor_index: None,
                        unstaged_anchor_order_rev: None,
                        staged: vec![],
                        staged_anchor: None,
                        staged_anchor_index: None,
                        staged_anchor_order_rev: None,
                    },
                );
                cx.notify();
            });
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Unstaged,
                            path: a.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        let selected = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Stash selected changes (2)" =>
            {
                Some(action.as_ref())
            }
            _ => None,
        });
        assert!(matches!(selected, Some(ContextMenuAction::OpenPopover {
            kind: PopoverKind::StashPrompt(StashSeed::Selected { repo_id: id, area: DiffArea::Unstaged, paths })
        }) if *id == repo_id && paths.as_slice() == [a.clone(), b.clone()]));

        let stage_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Stage (2)" => {
                Some((**action).clone())
            }
            _ => None,
        });

        match stage_action {
            Some(ContextMenuAction::StageSelectionOrPath {
                repo_id: rid,
                area,
                path,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(area, DiffArea::Unstaged);
                assert_eq!(path, a);
            }
            _ => panic!("expected Stage (2) to stage selected paths"),
        }
    });
}

#[gpui::test]
fn status_file_menu_uses_multi_selection_for_unstage(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(4);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_staged",
        std::process::id()
    ));

    let a = std::path::PathBuf::from("a.txt");
    let b = std::path::PathBuf::from("b.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![
                        gitcomet_core::domain::FileStatus {
                            path: a.clone(),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            conflict: None,
                            submodule: None,
                        },
                        gitcomet_core::domain::FileStatus {
                            path: b.clone(),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            conflict: None,
                            submodule: None,
                        },
                    ]),
                    unstaged: std::sync::Arc::new(vec![]),
                }
                .into(),
            );

            this.state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.details_pane.update(cx, |pane, cx| {
                pane.status_multi_selection.insert(
                    repo_id,
                    StatusMultiSelection {
                        explicit_section: Some(StatusSection::Staged),
                        untracked: vec![],
                        untracked_anchor: None,
                        unstaged: vec![],
                        unstaged_anchor: None,
                        unstaged_anchor_index: None,
                        unstaged_anchor_order_rev: None,
                        staged: vec![a.clone(), b.clone()],
                        staged_anchor: Some(a.clone()),
                        staged_anchor_index: None,
                        staged_anchor_order_rev: None,
                    },
                );
                cx.notify();
            });
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Staged,
                            path: a.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        assert!(model.items.iter().any(|entry| matches!(entry,
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Stash selected changes (2)"
                && matches!(action.as_ref(), ContextMenuAction::OpenPopover {
                    kind: PopoverKind::StashPrompt(StashSeed::Selected { repo_id: id, area: DiffArea::Staged, paths })
                } if *id == repo_id && paths.as_slice() == [a.clone(), b.clone()])
        )));
        let unstage_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Unstage (2)" => {
                Some((**action).clone())
            }
            _ => None,
        });

        match unstage_action {
            Some(ContextMenuAction::UnstageSelectionOrPath {
                repo_id: rid,
                area,
                path,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(area, DiffArea::Staged);
                assert_eq!(path, a);
            }
            _ => panic!("expected Unstage (2) to unstage selected paths"),
        }
    });
}

#[gpui::test]
fn status_file_menu_offers_resolve_actions_for_conflicts(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(5);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_conflict",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("conflict.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: path.clone(),
                        kind: gitcomet_core::domain::FileStatusKind::Conflicted,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Unstaged,
                            path: path.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        let has_ours = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Resolve using ours" =>
            {
                matches!(
                    action.as_ref(),
                    ContextMenuAction::CheckoutConflictSideSelectionOrPath {
                        repo_id: rid,
                        area: DiffArea::Unstaged,
                        path: p,
                        side: gitcomet_core::services::ConflictSide::Ours
                    } if *rid == repo_id && p.as_path() == path.as_path()
                )
            }
            _ => false,
        });
        let has_theirs = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Resolve using theirs" =>
            {
                matches!(
                    action.as_ref(),
                    ContextMenuAction::CheckoutConflictSideSelectionOrPath {
                        repo_id: rid,
                        area: DiffArea::Unstaged,
                        path: p,
                        side: gitcomet_core::services::ConflictSide::Theirs
                    } if *rid == repo_id && p.as_path() == path.as_path()
                )
            }
            _ => false,
        });
        // The row's left click opens the resolver; the menu does not repeat it.
        let has_manual = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.starts_with("Resolve manually"),
            _ => false,
        });
        let has_external_mergetool = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Open in external merge tool" =>
            {
                matches!(
                    action.as_ref(),
                    ContextMenuAction::LaunchMergetool {
                        repo_id: rid,
                        path: p
                    } if *rid == repo_id && p.as_path() == path.as_path()
                )
            }
            _ => false,
        });

        assert!(has_ours);
        assert!(has_theirs);
        assert!(!has_manual);
        assert!(has_external_mergetool);
        assert!(!model.entry_labels().contains(&"View diff in external tool"));
    });
}

#[gpui::test]
fn status_file_menu_hides_external_mergetool_for_staged_conflicts(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(7);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_staged_conflict",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("conflict.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: path.clone(),
                        kind: gitcomet_core::domain::FileStatusKind::Conflicted,
                        conflict: None,
                        submodule: None,
                    }]),
                    unstaged: std::sync::Arc::new(vec![]),
                }
                .into(),
            );
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Staged,
                            path: path.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        let has_external_mergetool = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => {
                label.as_ref().starts_with("Open in external merge tool")
            }
            _ => false,
        });
        let has_discard_changes = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Discard changes",
            _ => false,
        });
        assert!(!has_external_mergetool);
        assert!(!has_discard_changes);
    });
}

#[gpui::test]
fn status_file_menu_hides_permalink_for_local_only_branch(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(8);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_local_only_permalink",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("a.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: path.clone(),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            // `permalink-copy` exists only locally: a `blob/<branch>` link
            // would point at a nonexistent source on the forge.
            repo.head_branch = Loadable::Ready("permalink-copy".to_string());
            repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                name: "origin".to_string(),
                url: Some("git@github.com:Auto-Explore/GitComet.git".to_string()),
                default_branch: None,
            }]));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "main".to_string(),
                    target: gitcomet_core::domain::CommitId("deadbeef".into()),
                }]));

            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Unstaged,
                            path: path.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        let has_permalink = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Copy file permalink",
            _ => false,
        });
        assert!(!has_permalink);
    });
}

#[gpui::test]
fn status_file_menu_offers_permalink_for_pushed_branch(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(9);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_pushed_permalink",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("a.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: path.clone(),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            // `main` has a remote counterpart, so the permalink resolves.
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                name: "origin".to_string(),
                url: Some("git@github.com:Auto-Explore/GitComet.git".to_string()),
                default_branch: None,
            }]));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "main".to_string(),
                    target: gitcomet_core::domain::CommitId("deadbeef".into()),
                }]));

            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Unstaged,
                            path: path.clone(),
                        },
                        cx,
                    )
                })
            })
            .expect("expected status file context menu model");

        let permalink = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Copy file permalink" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        match permalink {
            Some(ContextMenuAction::CopyText {
                subject: "File link",
                text,
            }) => {
                assert_eq!(
                    text,
                    "https://github.com/Auto-Explore/GitComet/blob/main/a.txt"
                );
            }
            _ => panic!("expected Copy file permalink to copy the branch permalink"),
        }
    });
}

#[gpui::test]
fn status_file_menu_open_from_details_pane_does_not_double_lease_panic(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(6);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_reentrant",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("conflict.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: path.clone(),
                        kind: gitcomet_core::domain::FileStatusKind::Conflicted,
                        conflict: None,
                        submodule: None,
                    }]),
                }
                .into(),
            );
            this.state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            cx.notify();
        });
    });

    cx.update(|window, app| {
        let details_pane = view.read(app).details_pane.clone();
        let anchor = point(px(0.0), px(0.0));
        details_pane.update(app, |pane, cx| {
            pane.open_popover_at(
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path: path.clone(),
                },
                anchor,
                window,
                cx,
            );
        });
    });
}

/// Seed a repo whose unstaged lane holds `entries`, optionally with `selection`
/// marked in the unstaged bucket, and return the status-file menu for `clicked`.
fn status_menu_for(
    cx: &mut gpui::TestAppContext,
    entries: &[(&str, gitcomet_core::domain::FileStatusKind)],
    selection: &[&str],
    clicked: &str,
) -> ContextMenuModel {
    status_menu_kind_for(cx, entries, selection, clicked, |repo_id, path, _| {
        PopoverKind::StatusFileMenu {
            repo_id,
            area: DiffArea::Unstaged,
            path,
        }
    })
}

fn status_conflict_menu_for(
    cx: &mut gpui::TestAppContext,
    entries: &[(&str, gitcomet_core::domain::FileStatusKind)],
    selection: &[&str],
    clicked: &str,
) -> ContextMenuModel {
    status_menu_kind_for(cx, entries, selection, clicked, |repo_id, path, _| {
        PopoverKind::StatusConflictMenu {
            repo_id,
            area: DiffArea::Unstaged,
            path,
        }
    })
}

fn status_menu_kind_for(
    cx: &mut gpui::TestAppContext,
    entries: &[(&str, gitcomet_core::domain::FileStatusKind)],
    selection: &[&str],
    clicked: &str,
    kind: impl FnOnce(RepoId, std::path::PathBuf, &std::path::Path) -> PopoverKind,
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(7);
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_path_buf();
    let menu = kind(repo_id, clicked.into(), dir.path());

    let rows: Vec<_> = entries
        .iter()
        .map(|(path, kind)| gitcomet_core::domain::FileStatus {
            path: std::path::PathBuf::from(path),
            kind: *kind,
            conflict: None,
            submodule: None,
        })
        .collect();
    let (staged, unstaged) = match menu {
        PopoverKind::StatusFileMenu {
            area: DiffArea::Staged,
            ..
        } => (rows, vec![]),
        _ => (vec![], rows),
    };
    let selection: Vec<std::path::PathBuf> =
        selection.iter().map(std::path::PathBuf::from).collect();

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(staged),
                    unstaged: std::sync::Arc::new(unstaged),
                }
                .into(),
            );
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            // In the running app the host mirrors the UI model through an
            // observer; seed it directly so the menu model sees the repo.
            this.popover_host.update(cx, |host, _cx| {
                host.state = Arc::clone(&state);
            });
            if selection.len() > 1 {
                this.details_pane.update(cx, |pane, cx| {
                    pane.status_multi_selection.insert(
                        repo_id,
                        StatusMultiSelection {
                            explicit_section: Some(StatusSection::CombinedUnstaged),
                            untracked: vec![],
                            untracked_anchor: None,
                            unstaged: selection.clone(),
                            unstaged_anchor: selection.first().cloned(),
                            unstaged_anchor_index: None,
                            unstaged_anchor_order_rev: None,
                            staged: vec![],
                            staged_anchor: None,
                            staged_anchor_index: None,
                            staged_anchor_order_rev: None,
                        },
                    );
                    cx.notify();
                });
            }
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&menu, cx))
        })
        .expect("expected status file context menu model")
    })
}

/// Each entry's label and whether it is enabled, in menu order.
fn menu_entries(model: &ContextMenuModel) -> Vec<(String, bool)> {
    model
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } => Some((label.to_string(), disabled_reason.is_none())),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn status_conflict_menu_offers_only_resolve_actions(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_conflict_menu_for(
        cx,
        &[("conflict.txt", FileStatusKind::Conflicted)],
        &[],
        "conflict.txt",
    );

    let entries = menu_entries(&model);
    let labels: Vec<&str> = entries.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Resolve using ours",
            "Resolve using theirs",
            "Open in external merge tool",
            "Discard changes",
        ]
    );
    assert!(entries.iter().all(|(_, enabled)| *enabled), "{entries:?}");
    assert!(model.items.iter().any(|item| matches!(
        item,
        ContextMenuItem::Entry { label, action, .. }
            if label.as_ref() == "Discard changes"
                && matches!(
                    action.as_ref(),
                    ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                        area: DiffArea::Unstaged,
                        path,
                        ..
                    } if path.as_path() == std::path::Path::new("conflict.txt")
                )
    )));
}

#[gpui::test]
fn staged_submodule_keeps_its_menu_before_the_sidebar_loads(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;
    for initialized in [false, true] {
        let model = status_menu_kind_for(
            cx,
            &[("lib", FileStatusKind::Modified)],
            &[],
            "lib",
            |repo_id, path, root| {
                std::fs::create_dir(root.join(&path)).unwrap();
                if initialized {
                    std::fs::write(
                        root.join(&path).join(".git"),
                        "gitdir: ../.git/modules/lib\n",
                    )
                    .unwrap();
                }
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Staged,
                    path,
                }
            },
        );
        let entries = menu_entries(&model);
        assert_eq!(
            entries.contains(&("Open submodule".into(), true)),
            initialized
        );
        assert_eq!(
            entries.contains(&("Change pointer".into(), true)),
            initialized
        );
        assert_eq!(
            entries.contains(&("View diff in external tool".into(), true)),
            !initialized
        );
        if initialized {
            // A staged pointer discards back to HEAD's; Ctrl/Cmd+U stays Unstage.
            let discard_shortcut = model.items.iter().find_map(|item| match item {
                ContextMenuItem::Entry {
                    label, shortcut, ..
                } if label.as_ref() == "Discard changes" => Some(shortcut.clone()),
                _ => None,
            });
            assert_eq!(discard_shortcut, Some(None), "{entries:?}");
        }
    }
}

#[cfg(unix)]
#[gpui::test]
fn status_conflict_menu_treats_a_directory_link_as_a_file(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_menu_kind_for(
        cx,
        &[("link", FileStatusKind::Conflicted)],
        &[],
        "link",
        |repo_id, path, root| {
            std::os::unix::fs::symlink(".", root.join(&path)).unwrap();
            PopoverKind::StatusConflictMenu {
                repo_id,
                area: DiffArea::Unstaged,
                path,
            }
        },
    );

    assert_eq!(
        menu_entries(&model),
        [
            ("Resolve using ours".into(), true),
            ("Resolve using theirs".into(), true),
            ("Open in external merge tool".into(), false),
            ("Discard changes".into(), true),
        ]
    );
}

#[cfg(unix)]
#[gpui::test]
fn status_file_menu_disables_external_merge_for_a_dangling_symlink(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_menu_kind_for(
        cx,
        &[("link", FileStatusKind::Conflicted)],
        &[],
        "link",
        |repo_id, path, root| {
            std::os::unix::fs::symlink("missing", root.join(&path)).unwrap();
            PopoverKind::StatusFileMenu {
                repo_id,
                area: DiffArea::Unstaged,
                path,
            }
        },
    );
    let entries = menu_entries(&model);
    assert!(entries.contains(&("Open in external merge tool".into(), false)));
    assert!(entries.contains(&("Resolve using ours".into(), true)));
    assert!(entries.contains(&("Resolve using theirs".into(), true)));
}

#[gpui::test]
fn status_conflict_menu_counts_a_conflicted_selection(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_conflict_menu_for(
        cx,
        &[
            ("a.txt", FileStatusKind::Conflicted),
            ("b.txt", FileStatusKind::Conflicted),
        ],
        &["a.txt", "b.txt"],
        "a.txt",
    );

    assert_eq!(
        menu_entries(&model),
        [
            ("Resolve selected using ours (2)".to_string(), true),
            ("Resolve selected using theirs (2)".to_string(), true),
            (
                "Open in external merge tool (select 1 file)".to_string(),
                false
            ),
            ("Discard (2)".to_string(), true),
        ]
    );
}

#[gpui::test]
fn status_conflict_menu_for_a_resolved_file_is_the_file_menu(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    // A status refresh can resolve the row between its paint and the click.
    let model = status_conflict_menu_for(cx, &[("a.txt", FileStatusKind::Modified)], &[], "a.txt");

    let entries = menu_entries(&model);
    assert!(
        entries.iter().any(|(label, _)| label == "Stage"),
        "{entries:?}"
    );
}

#[gpui::test]
fn status_file_menu_enables_discard_for_a_conflict(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_menu_for(
        cx,
        &[("conflict.txt", FileStatusKind::Conflicted)],
        &[],
        "conflict.txt",
    );

    assert!(
        menu_entries(&model).contains(&("Discard changes".to_string(), true)),
        "{:?}",
        menu_entries(&model)
    );
}

fn gitignore_entry_label(model: &ContextMenuModel) -> Option<String> {
    model.items.iter().find_map(|item| match item {
        ContextMenuItem::Entry { label, .. } if label.contains(".gitignore") => {
            Some(label.to_string())
        }
        _ => None,
    })
}

#[gpui::test]
fn status_file_delete_confirms_the_clicked_worktree_file_in_each_section(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::FileStatusKind::{Added, Modified, Untracked};

    for (area, status) in [
        (DiffArea::Staged, Added),
        (DiffArea::Unstaged, Modified),
        (DiffArea::Unstaged, Untracked),
    ] {
        let model = status_menu_kind_for(
            cx,
            &[("note", status), ("other", status), ("third", status)],
            &["other", "third"],
            "note",
            |repo_id, path, root| {
                std::fs::write(root.join(&path), "working copy").unwrap();
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area,
                    path,
                }
            },
        );
        assert_eq!(
            menu_entries(&model).last(),
            Some(&("Delete file".into(), true))
        );
        assert!(matches!(
            super::file_actions::context_menu_action_for(&model, "Delete file"),
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::TrashFilesConfirm { repo_id: RepoId(7), area: actual, paths, .. }
            } if actual == area && paths.as_slice() == [std::path::Path::new("note")]
        ));
    }
}

#[gpui::test]
fn status_file_delete_cancel_keeps_the_selection_and_files(cx: &mut gpui::TestAppContext) {
    use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
    use gitcomet_core::domain::{FileStatus, FileStatusKind, RepoStatus};
    let repo_id = RepoId(1);
    let workdir = tempfile::tempdir().unwrap();
    let paths = vec![std::path::PathBuf::from("first"), "second".into()];
    let root = gitcomet_core::path_utils::canonicalize_or_original(workdir.path().to_path_buf());
    let mut repo = opening_repo_state(repo_id, &root);
    repo.open = Loadable::Ready(());
    repo.status = Loadable::Ready(
        RepoStatus {
            staged: Arc::new(vec![]),
            unstaged: Arc::new(
                paths
                    .iter()
                    .map(|path| {
                        std::fs::write(workdir.path().join(path), "contents").unwrap();
                        FileStatus {
                            path: path.clone(),
                            kind: FileStatusKind::Untracked,
                            conflict: None,
                            submodule: None,
                        }
                    })
                    .collect(),
            ),
        }
        .into(),
    );

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx);
        });
        let _ = window.draw(app);
        window.activate();
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let details = view.read(app).details_pane.clone();
        details.update(app, |pane, _| {
            pane.status_multi_selection.insert(
                repo_id,
                StatusMultiSelection {
                    untracked: paths.clone(),
                    ..Default::default()
                },
            );
        });
    });
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| {
                let menu = PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path: paths[0].clone(),
                };
                let model = host.context_menu_model(&menu, cx).unwrap();
                let action = super::file_actions::context_menu_action_for(&model, "Delete 2 files");
                host.context_menu_activate_action(action, window, cx);
            });
            let _ = window.draw(app);
        });
        cx.debug_bounds("trash_files_confirm")
            .expect("confirmation button");
        cx.debug_bounds("trash_files_cancel_hint")
            .expect("cancel shortcut");
    };
    let click_confirm = |cx: &mut gpui::VisualTestContext| {
        let center = cx.debug_bounds("trash_files_confirm").unwrap().center();
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
    };
    let assert_kept = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let view = view.read(app);
            assert!(!view.popover_host.read(app).is_open());
            assert_eq!(
                view.details_pane
                    .read(app)
                    .status_selected_paths_for_area(repo_id, DiffArea::Unstaged),
                paths
            );
        });
        for path in &paths {
            assert_eq!(
                std::fs::read(workdir.path().join(path)).unwrap(),
                b"contents"
            );
        }
    };
    open(cx);
    simulate_key_press(cx, "escape");
    assert_kept(cx);

    let dirty = root.join(&paths[0]);
    cx.update(|_, app| {
        let docs = view.read(app).documents.clone();
        docs.update(app, |docs, cx| {
            let buffer = docs.document_owner().create(
                gitcomet_core::filesystem::DocumentIdentity(dirty.clone()),
                None,
            );
            buffer.seat_text(1, Some(2), cx);
            buffer.retain_text("unsaved".into(), 0, 1);
            docs.adopt(buffer, cx);
        });
    });
    cx.run_until_parked();
    open(cx);
    cx.update(|_, app| {
        assert!(crate::app::filesystem_has_unsaved_buffers(
            std::slice::from_ref(&dirty),
            app
        ))
    });
    click_confirm(cx);
    cx.debug_bounds("filesystem_unsaved_edits_cancel_hint")
        .expect("unsaved edits prompt");
    simulate_key_press(cx, "escape");
    assert_kept(cx);

    open(cx);
    cx.update(|_, app| {
        view.read(app)
            .store
            .replace_snapshot_for_test(Arc::new(AppState::test_default()));
    });
    click_confirm(cx);
    assert_kept(cx);
}

#[gpui::test]
fn status_file_delete_takes_the_whole_selection_or_none(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind::{Conflicted, Deleted, Modified, Untracked};
    for (second, enabled) in [(Untracked, true), (Deleted, false), (Conflicted, false)] {
        let model = status_menu_kind_for(
            cx,
            &[("one", Modified), ("one", Modified), ("two", second)],
            &["one", "two"],
            "one",
            |repo_id, path, root| {
                std::fs::write(root.join(&path), "working copy").unwrap();
                std::fs::write(root.join("two"), "second").unwrap();
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path,
                }
            },
        );
        assert_eq!(
            menu_entries(&model).last(),
            Some(&("Delete 2 files".into(), enabled))
        );
        assert!(matches!(
            super::file_actions::context_menu_action_for(&model, "Delete 2 files"),
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::TrashFilesConfirm { paths, .. }
            } if paths.as_slice() == [std::path::Path::new("one"), std::path::Path::new("two")]
        ));
    }
}

#[gpui::test]
fn status_file_delete_skips_missing_conflicted_deleted_and_folder_rows(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::FileStatusKind::{Conflicted, Deleted, Modified, Untracked};
    for (name, status) in [
        ("missing", Modified),
        ("file", Deleted),
        ("file", Conflicted),
        ("folder", Untracked),
    ] {
        let model =
            status_menu_kind_for(cx, &[(name, status)], &[], name, |repo_id, path, root| {
                std::fs::write(root.join("file"), "working copy").unwrap();
                std::fs::create_dir(root.join("folder")).unwrap();
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path,
                }
            });
        assert!(
            !menu_entries(&model)
                .iter()
                .any(|(label, enabled)| label == "Delete file" && *enabled)
        );
    }
}

#[gpui::test]
fn status_file_menu_offers_gitignore_only_for_untracked(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let entries = &[
        ("build/out.log", FileStatusKind::Untracked),
        ("src/lib.rs", FileStatusKind::Modified),
    ];

    let untracked = status_menu_for(cx, entries, &[], "build/out.log");
    assert_eq!(
        gitignore_entry_label(&untracked).as_deref(),
        Some("Add to .gitignore")
    );

    let tracked = status_menu_for(cx, entries, &[], "src/lib.rs");
    assert_eq!(
        gitignore_entry_label(&tracked),
        None,
        "a tracked file keeps being tracked no matter what .gitignore says, so \
         the entry must not be offered at all"
    );
}

#[gpui::test]
fn status_file_menu_gitignore_entry_counts_the_selection(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_menu_for(
        cx,
        &[
            ("build/a.log", FileStatusKind::Untracked),
            ("build/b.log", FileStatusKind::Untracked),
            ("build/c.log", FileStatusKind::Untracked),
        ],
        &["build/a.log", "build/b.log", "build/c.log"],
        "build/a.log",
    );

    assert_eq!(
        gitignore_entry_label(&model).as_deref(),
        Some("Add 3 files to .gitignore")
    );

    let action = model.items.iter().find_map(|item| match item {
        ContextMenuItem::Entry { label, action, .. } if label.contains(".gitignore") => {
            Some((**action).clone())
        }
        _ => None,
    });
    match action {
        Some(ContextMenuAction::AddToGitignoreSelectionOrPath {
            repo_id: _,
            area,
            path,
        }) => {
            assert_eq!(area, DiffArea::Unstaged);
            assert_eq!(
                path,
                std::path::PathBuf::from("build/a.log"),
                "the payload carries the clicked row only; the selection is \
                 re-derived so cancelling the dialog cannot lose it"
            );
        }
        _ => panic!("expected AddToGitignoreSelectionOrPath"),
    }
}

#[gpui::test]
fn status_file_menu_hides_gitignore_for_a_mixed_selection(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::FileStatusKind;

    let model = status_menu_for(
        cx,
        &[
            ("build/a.log", FileStatusKind::Untracked),
            ("src/lib.rs", FileStatusKind::Modified),
        ],
        &["build/a.log", "src/lib.rs"],
        "build/a.log",
    );

    assert_eq!(
        gitignore_entry_label(&model),
        None,
        "one tracked path in the selection would get a pattern that does nothing"
    );
}

#[test]
fn discard_dialogs_note_ours_only_for_conflicted_targets() {
    use gitcomet_core::domain::FileStatusKind;

    let repo_id = RepoId(9);
    let mut repo = RepoState::new_opening(
        repo_id,
        gitcomet_core::domain::RepoSpec {
            workdir: std::path::PathBuf::from("repo"),
        },
    );
    let entry = |path: &str, kind| gitcomet_core::domain::FileStatus {
        path: path.into(),
        kind,
        conflict: None,
        submodule: None,
    };
    repo.status = Loadable::Ready(
        gitcomet_core::domain::RepoStatus {
            staged: Arc::new(vec![]),
            unstaged: Arc::new(vec![
                entry("a.txt", FileStatusKind::Conflicted),
                entry("b.txt", FileStatusKind::Modified),
            ]),
        }
        .into(),
    );
    let state = AppState {
        repos: vec![repo],
        ..AppState::test_default()
    };
    let note = |paths: &[&str]| {
        super::super::discard_changes_confirm::conflict_discard_note(
            &state,
            repo_id,
            paths.iter().map(Path::new),
        )
    };

    assert!(note(&["a.txt"]).is_some_and(|note| note.contains("ours")));
    assert!(note(&["b.txt", "a.txt"]).is_some());
    assert_eq!(note(&["b.txt"]), None);
}

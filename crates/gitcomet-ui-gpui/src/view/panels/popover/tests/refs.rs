use super::branch::{create_tracking_store, wait_until};
use super::*;
use gitcomet_core::domain::Upstream;
use gitcomet_state::msg::BranchOp;

fn click_debug_selector(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected {selector} in debug bounds"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn tag_menu_lists_delete_entries_for_commit_tags(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(2);
    let commit_id = CommitId("0123456789abcdef".into());
    let other_commit = CommitId("aaaaaaaaaaaaaaaa".into());
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_ui_test_{}_tag_menu", std::process::id()));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.history_state.log = Loadable::Ready(
                gitcomet_core::domain::LogPage {
                    commits: vec![gitcomet_core::domain::Commit {
                        id: commit_id.clone(),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "Hello".into(),
                        author: "Alice".into(),
                        time: SystemTime::UNIX_EPOCH,
                    }],
                    next_cursor: None,
                }
                .into(),
            );
            repo.tags = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::Tag {
                    name: "release".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
                gitcomet_core::domain::Tag {
                    name: "v1.0.0".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
                gitcomet_core::domain::Tag {
                    name: "other".to_string(),
                    target: other_commit,
                    created: None,
                },
            ]));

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
                        &PopoverKind::TagMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            name: None,
                        },
                        cx,
                    )
                })
            })
            .expect("expected tag context menu model");

        for name in ["release", "v1.0.0"] {
            let expected_label = format!("Delete tag {name}");
            let delete_action = model.items.iter().find_map(|item| match item {
                ContextMenuItem::Entry { label, action, .. }
                    if label.as_ref() == expected_label.as_str() =>
                {
                    Some((**action).clone())
                }
                _ => None,
            });
            match delete_action {
                Some(ContextMenuAction::DeleteTag {
                    repo_id: rid,
                    name: n,
                }) => {
                    assert_eq!(rid, repo_id);
                    assert_eq!(n, name);
                }
                _ => panic!("expected Delete tag {name} action"),
            }
        }

        let has_other = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Delete tag other",
            _ => false,
        });
        assert!(
            !has_other,
            "tag menu should only show tags on the clicked commit"
        );
    });
}

#[gpui::test]
fn tag_menu_with_name_is_scoped_to_that_tag(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(2);
    let commit_id = CommitId("0123456789abcdef".into());
    let other_commit = CommitId("aaaaaaaaaaaaaaaa".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_tag_menu_named",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.history_state.log = Loadable::Ready(
                gitcomet_core::domain::LogPage {
                    commits: vec![gitcomet_core::domain::Commit {
                        id: commit_id.clone(),
                        parent_ids: gitcomet_core::domain::CommitParentIds::new(),
                        summary: "Hello".into(),
                        author: "Alice".into(),
                        time: SystemTime::UNIX_EPOCH,
                    }],
                    next_cursor: None,
                }
                .into(),
            );
            repo.tags = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::Tag {
                    name: "release".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
                gitcomet_core::domain::Tag {
                    name: "v1.0.0".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
                gitcomet_core::domain::Tag {
                    name: "other".to_string(),
                    target: other_commit,
                    created: None,
                },
            ]));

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
                        &PopoverKind::TagMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            name: Some("v1.0.0".into()),
                        },
                        cx,
                    )
                })
            })
            .expect("expected tag context menu model");

        let has_label = |expected: &str| {
            model.items.iter().any(|item| match item {
                ContextMenuItem::Header(label) => label.as_ref() == expected,
                ContextMenuItem::Entry { label, .. } => label.as_ref() == expected,
                _ => false,
            })
        };
        assert!(has_label("Tag v1.0.0 on 01234567"));
        assert!(has_label("Delete tag v1.0.0"));
        assert!(!has_label("Delete tag release"));
    });
}
#[gpui::test]
fn tag_menu_lists_remote_push_and_delete_entries(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(20);
    let commit_id = CommitId("fedcba9876543210".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_tag_menu_remote",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
                name: "v2.0.0".to_string(),
                target: commit_id.clone(),
                created: None,
            }]));
            repo.remotes = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::Remote {
                    name: "upstream".to_string(),
                    url: None,
                    default_branch: None,
                },
                gitcomet_core::domain::Remote {
                    name: "origin".to_string(),
                    url: None,
                    default_branch: None,
                },
            ]));
            repo.remote_tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteTag {
                remote: "origin".to_string(),
                name: "v2.0.0".to_string(),
                target: commit_id.clone(),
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
                        &PopoverKind::TagMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            name: None,
                        },
                        cx,
                    )
                })
            })
            .expect("expected tag context menu model");

        for remote in ["origin", "upstream"] {
            let push_label = format!("Push tag v2.0.0 to {remote}");
            let push_action = model.items.iter().find_map(|item| match item {
                ContextMenuItem::Entry { label, action, .. }
                    if label.as_ref() == push_label.as_str() =>
                {
                    Some((**action).clone())
                }
                _ => None,
            });
            match push_action {
                Some(ContextMenuAction::PushTag {
                    repo_id: rid,
                    remote: r,
                    name,
                }) => {
                    assert_eq!(rid, repo_id);
                    assert_eq!(r, remote);
                    assert_eq!(name, "v2.0.0");
                }
                _ => panic!("expected Push tag action for remote {remote}"),
            }
        }

        let delete_label = "Delete tag v2.0.0 from origin";
        let delete_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == delete_label => {
                Some((**action).clone())
            }
            _ => None,
        });
        match delete_action {
            Some(ContextMenuAction::DeleteRemoteTag {
                repo_id: rid,
                remote: r,
                name,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(r, "origin");
                assert_eq!(name, "v2.0.0");
            }
            _ => panic!("expected Delete remote tag action for origin"),
        }

        let has_upstream_delete = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => {
                label.as_ref() == "Delete tag v2.0.0 from upstream"
            }
            _ => false,
        });
        assert!(
            !has_upstream_delete,
            "did not expect delete remote tag action for upstream without tag"
        );
    });
}

#[gpui::test]
fn combined_ref_menu_scopes_actions_to_expanded_tag(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(21);
    let commit_id = CommitId("0123456789abcdef".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_tag_ref_menu",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.tags = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::Tag {
                    name: "release".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
                gitcomet_core::domain::Tag {
                    name: "v1.0.0".to_string(),
                    target: commit_id.clone(),
                    created: None,
                },
            ]));
            repo.remotes = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::Remote {
                    name: "origin".to_string(),
                    url: None,
                    default_branch: None,
                },
                gitcomet_core::domain::Remote {
                    name: "upstream".to_string(),
                    url: None,
                    default_branch: None,
                },
            ]));
            repo.remote_tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteTag {
                remote: "origin".to_string(),
                name: "release".to_string(),
                target: commit_id.clone(),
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
                    host.expanded_history_ref = Some(HistoryMenuRef::Tag("release".into()));
                    host.context_menu_model(
                        &PopoverKind::CommitMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            refs: CommitMenuRefs::All,
                        },
                        cx,
                    )
                })
            })
            .expect("expected single tag context menu model");

        let labels = model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { label, .. } => Some(label.as_ref().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert!(labels.contains(&"Delete tag release".to_string()));
        assert!(labels.contains(&"Push tag release to origin".to_string()));
        assert!(labels.contains(&"Push tag release to upstream".to_string()));
        assert!(labels.contains(&"Delete tag release from origin".to_string()));
        assert!(
            labels
                .iter()
                .filter(|label| label.contains("v1.0.0"))
                .all(|label| label == "Tag v1.0.0"),
            "sibling groups remain visible, with only the chosen tag's actions expanded"
        );
    });
}

#[gpui::test]
fn tag_ref_menu_requests_remote_tags_when_not_loaded(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));

    let repo_id = RepoId(22);
    let commit_id = CommitId("fedcba9876543210".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_tag_ref_lazy_remote_tags",
        std::process::id()
    ));
    let mut repo = RepoState::new_opening(
        repo_id,
        gitcomet_core::domain::RepoSpec {
            workdir: workdir.clone(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
        name: "release".to_string(),
        target: commit_id.clone(),
        created: None,
    }]));
    repo.remote_tags = Loadable::NotLoaded;

    store.replace_snapshot_for_test(Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    }));

    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CommitMenu {
                        repo_id,
                        commit_id: commit_id.clone(),
                        refs: CommitMenuRefs::All,
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });

    wait_until("CommitMenu to request remote tags", || {
        store
            .snapshot()
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .is_some_and(|repo| !matches!(repo.remote_tags, Loadable::NotLoaded))
    });
}

#[gpui::test]
fn create_tag_prompt_escape_cancels(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-escape");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to close create-tag popover");
    assert!(
        repo.actions().is_empty(),
        "expected Escape to cancel without creating a tag"
    );
}

#[gpui::test]
fn create_tag_prompt_renders_shortcut_hints_and_separators(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) = create_tracking_store("create-tag-shortcuts");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.debug_bounds("create_tag_cancel_hint")
        .expect("expected create-tag Cancel shortcut hint");
    cx.debug_bounds("create_tag_go_hint")
        .expect("expected create-tag Create shortcut hint");
    cx.debug_bounds("create_tag_cancel_end_slot_separator")
        .expect("expected create-tag Cancel shortcut separator");
    cx.debug_bounds("create_tag_go_end_slot_separator")
        .expect("expected create-tag Create shortcut separator");
}

#[gpui::test]
fn create_tag_prompt_cancel_button_closes(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-cancel-click");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "create_tag_cancel_hint");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        !is_open,
        "expected clicking Cancel to close create-tag popover"
    );
    assert!(
        repo.actions().is_empty(),
        "expected clicking Cancel to avoid tag creation"
    );
}

#[gpui::test]
fn create_tag_prompt_create_button_click_creates_and_closes(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-create-click");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.create_tag_input
                    .update(cx, |input, cx| input.set_text("v2.0.0", cx));
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "create_tag_go_hint");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        !is_open,
        "expected clicking Create to close create-tag popover"
    );

    wait_until("create-tag click repo actions", || {
        repo.actions() == vec!["tag:v2.0.0:HEAD".to_string()]
    });
}

#[gpui::test]
fn create_tag_prompt_create_button_click_with_empty_input_does_not_close_or_create(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-empty-click");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    click_debug_selector(cx, "create_tag_go_hint");
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected clicking disabled Create to keep create-tag popover open"
    );

    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected clicking disabled Create to avoid tag creation"
    );
}

#[gpui::test]
fn create_tag_prompt_enter_creates_and_closes(cx: &mut gpui::TestAppContext) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                assert!(
                    host.create_tag_disabled_reason(cx).is_some(),
                    "expected empty create-tag input to disable Create"
                );
                // The button's gate and the submit's gate have to be the same
                // predicate: git rejects a ref ending in `/`, and `submit`
                // returns early on one — an enabled button over that input is a
                // click that silently does nothing.
                host.create_tag_input
                    .update(cx, |input, cx| input.set_text("v1.0/", cx));
                assert!(
                    host.create_tag_disabled_reason(cx).is_some(),
                    "expected a trailing-slash name to disable Create"
                );
                host.create_tag_input
                    .update(cx, |input, cx| input.set_text("v1.0.0", cx));
                assert!(
                    host.create_tag_disabled_reason(cx).is_none(),
                    "expected non-empty create-tag input to enable Create"
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Enter to close create-tag popover");

    wait_until("create-tag repo actions", || {
        repo.actions() == vec!["tag:v1.0.0:HEAD".to_string()]
    });
}

#[gpui::test]
fn create_tag_prompt_enter_with_empty_input_does_not_close_or_create(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events, repo, _workdir) = create_tracking_store("create-tag-empty-enter");
    let repo_id = store.snapshot().active_repo.expect("expected active repo");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));

    cx.update(|window, app| {
        app.bind_keys([gpui::KeyBinding::new(
            "enter",
            crate::kit::Enter,
            Some("TextInput"),
        )]);
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CreateTagPrompt {
                        repo_id,
                        target: "HEAD".to_string(),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                assert!(
                    host.create_tag_disabled_reason(cx).is_some(),
                    "expected empty create-tag input to disable Create"
                );
            });
        });
    });

    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(
        is_open,
        "expected Enter to respect the disabled Create action when the tag name is empty"
    );

    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        repo.actions().is_empty(),
        "expected empty create-tag input to avoid tag creation"
    );
}

#[gpui::test]
fn remote_menu_lists_fetch_and_prune_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(21);
    let remote_name = "origin".to_string();
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_remote_menu_prune",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                name: remote_name.clone(),
                url: None,
                default_branch: None,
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
                        &PopoverKind::remote(
                            repo_id,
                            RemotePopoverKind::Menu {
                                name: remote_name.clone(),
                            },
                        ),
                        cx,
                    )
                })
            })
            .expect("expected remote context menu model");

        let fetch = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Fetch" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            fetch,
            Some(ContextMenuAction::FetchRemote { repo_id: rid, remote }) if rid == repo_id && remote == remote_name
        ));

        let prune_branches = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Prune merged branches" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            prune_branches,
            Some(ContextMenuAction::PruneMergedBranches { repo_id: rid }) if rid == repo_id
        ));

        let prune_tags = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Prune local tags" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            prune_tags,
            Some(ContextMenuAction::PruneLocalTags { repo_id: rid }) if rid == repo_id
        ));
    });
}

fn web_remote(name: &str, url: Option<&str>) -> gitcomet_core::domain::Remote {
    gitcomet_core::domain::Remote {
        name: name.to_string(),
        url: url.map(str::to_string),
        default_branch: None,
    }
}

/// The context menu `kind` builds for a repository with these remotes.
fn remote_menu_model_with(
    cx: &mut gpui::TestAppContext,
    remotes: Vec<gitcomet_core::domain::Remote>,
    kind: RemotePopoverKind,
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(22);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_remote_web_menu"),
                },
            );
            repo.remotes = Loadable::Ready(Arc::new(remotes));
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    // A separate update: the host picks the state up when effects flush.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(&PopoverKind::remote(repo_id, kind), cx)
            })
        })
        .expect("expected a context menu model")
    })
}

fn entry_ix(model: &ContextMenuModel, wanted: &str) -> usize {
    model
        .items
        .iter()
        .position(
            |item| matches!(item, ContextMenuItem::Entry { label, .. } if label.as_ref() == wanted),
        )
        .unwrap_or_else(|| panic!("expected a `{wanted}` entry"))
}

#[gpui::test]
fn remote_menu_opens_that_remotes_web_page(cx: &mut gpui::TestAppContext) {
    let model = remote_menu_model_with(
        cx,
        vec![
            web_remote("origin", Some("git@github.com:org/repo.git")),
            web_remote("upstream", Some("https://gitlab.com/upstream/repo.git")),
        ],
        RemotePopoverKind::Menu {
            name: "upstream".to_string(),
        },
    );

    let ix = entry_ix(&model, "Open in web browser");
    let ContextMenuItem::Entry {
        disabled_reason,
        action,
        ..
    } = &model.items[ix]
    else {
        unreachable!();
    };
    assert!(disabled_reason.is_none());
    assert!(matches!(
        action.as_ref(),
        ContextMenuAction::OpenWebUrl { url } if url == "https://gitlab.com/upstream/repo"
    ));
    assert_eq!(
        model.tooltip(ix).map(|tip| tip.as_ref()),
        Some("https://gitlab.com/upstream/repo")
    );
    assert_eq!(
        entry_ix(&model, "Edit fetch URL"),
        ix + 1,
        "it leads the remote's URL group"
    );
}

#[gpui::test]
fn remote_menu_disables_open_in_web_browser_without_a_web_page(cx: &mut gpui::TestAppContext) {
    for (name, reason) in [
        ("local", "This remote's URL doesn't point to a web page"),
        ("no-url", "This remote has no URL"),
    ] {
        let model = remote_menu_model_with(
            cx,
            vec![
                web_remote("local", Some("/srv/git/repo.git")),
                web_remote("no-url", None),
            ],
            RemotePopoverKind::Menu {
                name: name.to_string(),
            },
        );
        let ix = entry_ix(&model, "Open in web browser");
        assert!(
            matches!(
                &model.items[ix],
                ContextMenuItem::Entry {
                    disabled_reason: Some(_),
                    ..
                }
            ),
            "{name}"
        );
        assert_eq!(model.tooltip(ix).map(|tip| tip.as_ref()), Some(reason));
    }
}

#[gpui::test]
fn open_in_browser_picker_lists_web_remotes_origin_first(cx: &mut gpui::TestAppContext) {
    let model = remote_menu_model_with(
        cx,
        vec![
            web_remote("backup", Some("https://gitlab.com/org/backup.git")),
            web_remote("local", Some("/srv/git/repo.git")),
            web_remote("origin", Some("git@github.com:org/repo.git")),
            web_remote("upstream", Some("https://github.com/other/repo.git")),
        ],
        RemotePopoverKind::OpenInBrowserMenu,
    );

    let entries: Vec<(usize, &str, Option<&str>, &str)> = model
        .items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label,
                shortcut,
                action,
                ..
            } => match action.as_ref() {
                ContextMenuAction::OpenWebUrl { url } => Some((
                    ix,
                    label.as_ref(),
                    shortcut.as_ref().map(|s| s.as_ref()),
                    url.as_str(),
                )),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let rows: Vec<_> = entries
        .iter()
        .map(|(_, label, shortcut, url)| (*label, *shortcut, *url))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "origin — github.com/org/repo",
                Some("1"),
                "https://github.com/org/repo"
            ),
            (
                "backup — gitlab.com/org/backup",
                Some("2"),
                "https://gitlab.com/org/backup"
            ),
            (
                "upstream — github.com/other/repo",
                Some("3"),
                "https://github.com/other/repo"
            ),
        ],
        "local remotes have no page to list"
    );
    let (origin_ix, backup_ix) = (entries[0].0, entries[1].0);
    assert_eq!(model.first_selectable(), Some(origin_ix));
    assert_eq!(
        super::super::context_menu::context_menu_shortcut_entry_ix(&model, "2"),
        Some(backup_ix)
    );
    assert_eq!(
        model.tooltip(origin_ix).map(|tip| tip.as_ref()),
        Some("https://github.com/org/repo")
    );
}

fn picker_entries(model: &ContextMenuModel) -> Vec<(usize, String, Option<String>)> {
    model
        .items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label, shortcut, ..
            } => Some((
                ix,
                label.to_string(),
                shortcut.as_ref().map(|s| s.to_string()),
            )),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn open_in_browser_picker_numbers_only_the_first_nine_rows(cx: &mut gpui::TestAppContext) {
    let remotes = (0..11)
        .map(|n| {
            let name = format!("fork{n:02}");
            let url = format!("https://github.com/{name}/repo.git");
            web_remote(&name, Some(&url))
        })
        .collect();
    let model = remote_menu_model_with(cx, remotes, RemotePopoverKind::OpenInBrowserMenu);

    let shortcuts: Vec<Option<String>> = picker_entries(&model)
        .into_iter()
        .map(|(_, _, shortcut)| shortcut)
        .collect();
    let mut expected: Vec<Option<String>> = (1..=9).map(|n| Some(n.to_string())).collect();
    expected.extend([None, None]);
    assert_eq!(shortcuts, expected, "digits run out after nine rows");
    assert_eq!(
        super::super::context_menu::context_menu_shortcut_entry_ix(&model, "0"),
        None,
        "0 is not a row key"
    );
}

#[gpui::test]
fn open_in_browser_picker_selectors_follow_row_position(cx: &mut gpui::TestAppContext) {
    // Remote names may contain `/`, so selectors use positions, not names.
    let model = remote_menu_model_with(
        cx,
        vec![
            web_remote("origin", Some("git@github.com:org/repo.git")),
            web_remote("team/fork", Some("https://github.com/team/fork.git")),
        ],
        RemotePopoverKind::OpenInBrowserMenu,
    );
    let entries = picker_entries(&model);
    let (fork_ix, fork_label, _) = &entries[1];
    assert_eq!(fork_label, "team/fork — github.com/team/fork");
    assert_eq!(
        model
            .entry_debug_selectors
            .get(fork_ix)
            .map(|selector| selector.as_ref()),
        Some("open_remote_in_browser_1")
    );
}

#[gpui::test]
fn open_in_browser_picker_lists_a_shared_page_once(cx: &mut gpui::TestAppContext) {
    let model = remote_menu_model_with(
        cx,
        vec![
            web_remote("https", Some("https://github.com/org/repo.git")),
            web_remote("origin", Some("git@github.com:org/repo.git")),
            web_remote("upstream", Some("https://gitlab.com/upstream/repo.git")),
        ],
        RemotePopoverKind::OpenInBrowserMenu,
    );
    let labels: Vec<String> = picker_entries(&model)
        .into_iter()
        .map(|(_, label, _)| label)
        .collect();
    assert_eq!(
        labels,
        [
            "origin — github.com/org/repo",
            "upstream — gitlab.com/upstream/repo"
        ]
    );
}

#[gpui::test]
fn remote_menu_never_puts_credentials_in_the_link(cx: &mut gpui::TestAppContext) {
    let model = remote_menu_model_with(
        cx,
        vec![web_remote(
            "origin",
            Some("https://user:token@github.com/org/repo.git"),
        )],
        RemotePopoverKind::Menu {
            name: "origin".to_string(),
        },
    );
    let ix = entry_ix(&model, "Open in web browser");
    let ContextMenuItem::Entry { action, .. } = &model.items[ix] else {
        unreachable!();
    };
    assert!(matches!(
        action.as_ref(),
        ContextMenuAction::OpenWebUrl { url } if url == "https://github.com/org/repo"
    ));
    assert_eq!(
        model.tooltip(ix).map(|tip| tip.as_ref()),
        Some("https://github.com/org/repo")
    );
}

#[gpui::test]
fn open_in_browser_picker_shows_an_empty_state(cx: &mut gpui::TestAppContext) {
    let model = remote_menu_model_with(
        cx,
        vec![web_remote("local", Some("/srv/git/repo.git"))],
        RemotePopoverKind::OpenInBrowserMenu,
    );
    assert_eq!(model.first_selectable(), None);
    assert!(model.items.iter().any(|item| matches!(
        item,
        ContextMenuItem::Label(text) if text.as_ref() == "No remote has a web page to open"
    )));
}

#[gpui::test]
fn local_branch_menu_has_pull_merge_and_squash_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(22);
    let branch_name = "refs/heads/feature".to_string();
    let full = format!("refs/heads/{branch_name}");
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_local_branch_menu_merge",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.branches = Loadable::Ready(Arc::new(Vec::new()));
            repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));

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
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::local(branch_name.clone()),
                        },
                        cx,
                    )
                })
            })
            .expect("expected branch context menu model");

        let updates = model.submenu(&format!("Update or push “{branch_name}”"));
        assert_eq!(
            updates.entry_labels(),
            ["Fast-forward to upstream", "Fetch and fast-forward", "Push branch"]
        );
        assert!(!model.entry_labels().contains(&"Fetch and fast-forward"));

        let pull_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Pull into current" => Some(((**action).clone(), disabled_reason.is_some())),
            _ => None,
        });

        match pull_entry {
            Some((
                ContextMenuAction::PullBranch {
                    repo_id: rid,
                    remote,
                    branch,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(remote, ".");
                assert_eq!(branch, branch_name);
                assert!(!disabled);
            }
            _ => panic!("expected Pull into current entry with PullBranch action"),
        }

        let merge = model.submenu("Merge");
        assert_eq!(merge.entry_labels(), ["Merge into current", "Merge into current (no fast-forward)", "Squash into current"]);
        let merge_entry = merge.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Merge into current" => Some(((**action).clone(), disabled_reason.is_some())),
            _ => None,
        });

        match merge_entry {
            Some((
                ContextMenuAction::MergeRef {
                    repo_id: rid,
                    reference,
                    fast_forward: MergeFastForward::Allow,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(reference, full);
                assert!(!disabled);
            }
            _ => panic!("expected Merge into current entry with MergeRef action"),
        }
        assert!(merge.items.iter().any(|item| matches!(
            item,
            ContextMenuItem::Entry { label, action, disabled_reason: None, .. }
                if label.as_ref() == "Merge into current (no fast-forward)"
                    && matches!(
                        &**action,
                        ContextMenuAction::MergeRef {
                            repo_id: rid,
                            reference,
                            fast_forward: MergeFastForward::Never,
                        } if *rid == repo_id && *reference == full
                    )
        )));

        let squash_entry = merge.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Squash into current" => Some(((**action).clone(), disabled_reason.is_some())),
            _ => None,
        });

        match squash_entry {
            Some((
                ContextMenuAction::SquashRef {
                    repo_id: rid,
                    reference,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(reference, full);
                assert!(!disabled);
            }
            _ => panic!("expected Squash into current entry with SquashRef action"),
        }

        assert!(model.items.iter().any(|entry| matches!(entry,
            ContextMenuItem::Entry { action, .. } if matches!(&**action,
                ContextMenuAction::OpenPopover { kind: PopoverKind::RebaseOntoConfirm { onto, .. } } if onto == &full)
        )));

        let create_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Create branch" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            create_entry,
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateBranchFromRefPrompt {
                    repo_id: rid,
                    target,
                    ..
                }
            }) if rid == repo_id && target == format!("refs/heads/{branch_name}")
        ));

        let has_pull_into_current = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Pull into current",
            _ => false,
        });
        assert!(has_pull_into_current);
    });
}

#[gpui::test]
fn branch_menu_pin_entry_toggles_and_relabels(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(24);
    let branch_name = "feature/pinned".to_string();
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_branch_menu_pin",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.remote_branches = Loadable::Ready(Arc::new(
                [("team", "alice/main"), ("team/alice", "main")]
                    .into_iter()
                    .map(|(remote, name)| gitcomet_core::domain::RemoteBranch {
                        remote: remote.into(),
                        name: name.into(),
                        target: gitcomet_core::domain::CommitId("aaaaaaaa".into()),
                    })
                    .collect(),
            ));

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

    // Drive the popover host directly: activating its actions from inside a
    // `GitCometView` update would double-lease the root view, which the real
    // click path never does.
    let host = cx.update(|_window, app| view.read(app).popover_host.clone());

    let pin_entry = |cx: &mut gpui::VisualTestContext, target: BranchMenuTarget| {
        cx.update(|_window, app| {
            let model = host
                .update(app, |host, cx| {
                    host.context_menu_model(&PopoverKind::BranchMenu { repo_id, target }, cx)
                })
                .expect("expected branch context menu model");

            model
                .items
                .iter()
                .find_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. }
                        if matches!(**action, ContextMenuAction::ToggleSidebarPin { .. }) =>
                    {
                        Some((label.to_string(), (**action).clone()))
                    }
                    _ => None,
                })
                .expect("expected a pin entry in the branch menu")
        })
    };

    let (label, action) = pin_entry(cx, BranchMenuTarget::local(branch_name.clone()));
    assert_eq!(label, "Pin branch");
    assert!(matches!(
        action,
        ContextMenuAction::ToggleSidebarPin {
            repo_id: rid,
            ref key,
        } if rid == repo_id && *key == format!("local:{branch_name}")
    ));

    cx.update(|window, app| {
        host.update(app, |host, cx| {
            host.context_menu_activate_action(action.clone(), window, cx);
        });
    });
    cx.run_until_parked();

    let (label, _) = pin_entry(cx, BranchMenuTarget::local(branch_name.clone()));
    assert_eq!(
        label, "Unpin branch",
        "expected the pin entry to flip once the branch is pinned"
    );
    let first = BranchMenuTarget::remote("team", "alice/main");
    let other = BranchMenuTarget::remote("team/alice", "main");
    for target in [first.clone(), other.clone()] {
        let (label, action) = pin_entry(cx, target.clone());
        assert_eq!(label, "Pin branch", "{target:?} has its own pin");
        cx.update(|window, app| {
            host.update(app, |host, cx| {
                host.context_menu_activate_action(action, window, cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(pin_entry(cx, target).0, "Unpin branch");
    }
    let count = cx.update(|_, app| {
        host.read(app)
            .pinned_branch_count(repo_id, BranchSection::Remote)
    });
    assert_eq!(count, 2, "both pinned rows must be visible");
}

#[gpui::test]
fn remote_branch_menu_has_pull_merge_and_squash_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(23);
    let tip = "cafebabe";
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_remote_branch_menu_merge",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.branches = Loadable::Ready(Arc::new(Vec::new()));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "feature/awesome".into(),
                    target: CommitId("cafebabe".into()),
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
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "feature/awesome"),
                        },
                        cx,
                    )
                })
            })
            .expect("expected branch context menu model");

        let pull_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Pull into current" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match pull_entry {
            Some((
                ContextMenuAction::PullBranch {
                    repo_id: rid,
                    remote,
                    branch,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(remote, "origin");
                assert_eq!(branch, "feature/awesome");
                assert!(!disabled);
            }
            _ => panic!("expected Pull into current entry with PullBranch action"),
        }

        let merge = model.submenu("Merge");
        assert_eq!(
            merge.entry_labels(),
            [
                "Merge into current",
                "Merge into current (no fast-forward)",
                "Squash into current"
            ]
        );
        let merge_entry = merge.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Merge into current" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match merge_entry {
            Some((
                ContextMenuAction::MergeRef {
                    repo_id: rid,
                    reference,
                    fast_forward: MergeFastForward::Allow,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(reference, tip);
                assert!(!disabled);
            }
            _ => panic!("expected Merge into current entry with MergeRef action"),
        }
        assert!(merge.items.iter().any(|item| matches!(
            item,
            ContextMenuItem::Entry { label, action, disabled_reason: None, .. }
                if label.as_ref() == "Merge into current (no fast-forward)"
                    && matches!(
                        &**action,
                        ContextMenuAction::MergeRef {
                            repo_id: rid,
                            reference,
                            fast_forward: MergeFastForward::Never,
                        } if *rid == repo_id && *reference == tip
                    )
        )));

        let squash_entry = merge.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Squash into current" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match squash_entry {
            Some((
                ContextMenuAction::SquashRef {
                    repo_id: rid,
                    reference,
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(reference, tip);
                assert!(!disabled);
            }
            _ => panic!("expected Squash into current entry with SquashRef action"),
        }

        let create_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Create branch" => {
                Some((**action).clone())
            }
            _ => None,
        });
        assert!(matches!(
            create_entry,
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateBranchFromRefPrompt {
                    repo_id: rid,
                    target,
                    ..
                }
            }) if rid == repo_id && target == tip
        ));
    });
}

#[gpui::test]
fn remote_branch_menu_preserves_exact_identity_and_uses_its_loaded_tip(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(2301);
    let selected_tip = CommitId("2222222222222222222222222222222222222222".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::path::PathBuf::from("/tmp/exact-remote-menu"),
                },
            );
            repo.head_branch = Loadable::Ready("feature/local".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "feature/local".to_string(),
                target: CommitId("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            }]));
            // Both exact refs intentionally render as `team/alice/main`.
            repo.remote_branches = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::RemoteBranch {
                    remote: "team".to_string(),
                    name: "alice/main".to_string(),
                    target: CommitId("1111111111111111111111111111111111111111".into()),
                },
                gitcomet_core::domain::RemoteBranch {
                    remote: "team/alice".to_string(),
                    name: "main".to_string(),
                    target: selected_tip.clone(),
                },
            ]));
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("team/alice", "main"),
                        },
                        cx,
                    )
                })
            })
            .expect("remote branch menu");
        let action = |label: &str| {
            model
                .items
                .iter()
                .chain(&model.submenu("Merge").items)
                .find_map(|item| match item {
                    ContextMenuItem::Entry {
                        label: candidate,
                        action,
                        ..
                    } if candidate.as_ref() == label => Some((**action).clone()),
                    _ => None,
                })
        };

        assert!(matches!(
            action("Checkout"),
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::CheckoutRemoteBranchPrompt { remote, branch, .. }
            }) if remote == "team/alice" && branch == "main"
        ));
        assert!(matches!(
            action("Pull into current"),
            Some(ContextMenuAction::PullBranch { remote, branch, .. })
                if remote == "team/alice" && branch == "main"
        ));
        assert!(matches!(
            action("Delete remote branch"),
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::Repo {
                    kind: RepoPopoverKind::Remote(RemotePopoverKind::DeleteBranchConfirm {
                        remote,
                        branch,
                    }),
                    ..
                }
            }) if remote == "team/alice" && branch == "main"
        ));
        assert!(matches!(
            action("Set as tracking upstream"),
            Some(ContextMenuAction::BranchOp {
                op: Some(BranchOp::SetUpstream {
                    upstream: Upstream { remote, branch },
                    ..
                }),
                ..
            }) if remote == "team/alice" && branch == "main"
        ));

        let selected_tip = selected_tip.as_ref();
        assert!(matches!(
            action("Create branch"),
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::CreateBranchFromRefPrompt { target, .. }
            }) if target == selected_tip
        ));
        assert!(matches!(
            action("Merge into current"),
            Some(ContextMenuAction::MergeRef { reference, .. }) if reference == selected_tip
        ));
        assert!(matches!(
            action("Merge into current (no fast-forward)"),
            Some(ContextMenuAction::MergeRef {
                reference,
                fast_forward: MergeFastForward::Never,
                ..
            }) if reference == selected_tip
        ));
        assert!(matches!(
            action("Squash into current"),
            Some(ContextMenuAction::SquashRef { reference, .. }) if reference == selected_tip
        ));
        assert!(matches!(
            action("Rebase feature/local onto team/alice/main"),
            Some(ContextMenuAction::OpenPopover {
                kind: PopoverKind::RebaseOntoConfirm { onto, .. }
            }) if onto == selected_tip
        ));
    });
}

#[gpui::test]
fn remote_branch_menu_offers_squash_in_its_merge_submenu(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(232);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_remote_branch_menu_render",
        std::process::id()
    ));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "feature/awesome".into(),
                    target: CommitId("cafebabe".into()),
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
        let _ = window.draw(app);
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::BranchMenu {
                        repo_id,
                        target: BranchMenuTarget::remote("origin", "feature/awesome"),
                    },
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let merge = cx.debug_bounds("context_menu_merge").unwrap();
    cx.simulate_click(merge.center(), gpui::Modifiers::default());
    crate::view::test_support::redraw(cx);
    cx.debug_bounds("context_menu_squash_into_current")
        .expect("expected remote branch squash entry to render");
}

#[gpui::test]
fn remote_branch_menu_only_enables_unlink_for_active_branch_upstream(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(230);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_remote_branch_menu_unlink",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("feature/local".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "feature/local".to_string(),
                target: CommitId("deadbeef".into()),
                upstream: Some(gitcomet_core::domain::Upstream {
                    remote: "origin".to_string(),
                    branch: "feature/awesome".to_string(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            }]));
            repo.remote_branches = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "feature/awesome".to_string(),
                    target: CommitId("deadbeef".into()),
                },
                gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "main".to_string(),
                    target: CommitId("cafebabe".into()),
                },
            ]));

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
        let enabled_model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "feature/awesome"),
                        },
                        cx,
                    )
                })
            })
            .expect("expected enabled remote branch context menu model");

        let enabled_entry = enabled_model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Unlink upstream branch" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match enabled_entry {
            Some((
                ContextMenuAction::BranchOp {
                    repo_id: rid,
                    op: Some(BranchOp::UnsetUpstream { branch }),
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(branch, "feature/local");
                assert!(!disabled);
            }
            _ => panic!("expected enabled unlink upstream entry"),
        }

        let disabled_model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "main"),
                        },
                        cx,
                    )
                })
            })
            .expect("expected disabled remote branch context menu model");

        let disabled_entry = disabled_model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Unlink upstream branch" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match disabled_entry {
            Some((
                ContextMenuAction::BranchOp {
                    repo_id: rid,
                    op: Some(BranchOp::UnsetUpstream { branch }),
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(branch, "feature/local");
                assert!(disabled);
            }
            _ => panic!("expected disabled unlink upstream entry"),
        }
    });
}

#[gpui::test]
fn remote_branch_menu_offers_set_tracking_upstream_only_without_current_upstream(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(231);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_remote_branch_menu_set_tracking_upstream",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("feature/local".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "feature/local".to_string(),
                target: CommitId("deadbeef".into()),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            }]));
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".to_string(),
                    name: "feature/awesome".to_string(),
                    target: CommitId("cafebabe".into()),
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
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "feature/awesome"),
                        },
                        cx,
                    )
                })
            })
            .expect("expected remote branch context menu model");

        let set_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Set as tracking upstream" => {
                Some(((**action).clone(), disabled_reason.is_some()))
            }
            _ => None,
        });

        match set_entry {
            Some((
                ContextMenuAction::BranchOp {
                    repo_id: rid,
                    op: Some(BranchOp::SetUpstream { branch, upstream }),
                },
                disabled,
            )) => {
                assert_eq!(rid, repo_id);
                assert_eq!(branch, "feature/local");
                assert_eq!(upstream.remote, "origin");
                assert_eq!(upstream.branch, "feature/awesome");
                assert!(!disabled);
            }
            _ => panic!("expected enabled set upstream entry"),
        }

        let unlink_entry = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                ..
            } if label.as_ref() == "Unlink upstream branch" => Some(disabled_reason.is_some()),
            _ => None,
        });
        assert_eq!(unlink_entry, None);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("feature/local".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "feature/local".to_string(),
                target: CommitId("deadbeef".into()),
                upstream: Some(gitcomet_core::domain::Upstream {
                    remote: "origin".to_string(),
                    branch: "main".to_string(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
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
        let model_with_upstream = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "main"),
                        },
                        cx,
                    )
                })
            })
            .expect("expected remote branch context menu model after upstream update");

        let has_set_entry = model_with_upstream.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Set as tracking upstream",
            _ => false,
        });
        assert!(
            !has_set_entry,
            "did not expect Set as tracking upstream when current branch already tracks a remote"
        );
    });
}

#[gpui::test]
fn pull_and_push_picker_headers_include_tracking_branch_name(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(401);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_pull_push_picker_header_branch_name",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready("feature/local".to_string());
            repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                name: "feature/local".to_string(),
                target: CommitId("deadbeef".into()),
                upstream: Some(gitcomet_core::domain::Upstream {
                    remote: "origin".to_string(),
                    branch: "feature/awesome".to_string(),
                }),
                divergence: None,
                publication: Default::default(),
                committed_at: None,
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
        let pull_model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(&PopoverKind::PullPicker, cx)
                })
            })
            .expect("expected pull context menu model");
        let push_model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(&PopoverKind::PushPicker, cx)
                })
            })
            .expect("expected push context menu model");

        assert!(matches!(
            pull_model.items.first(),
            Some(ContextMenuItem::Header(title))
                if title.as_ref() == "Pull origin/feature/awesome"
        ));
        assert!(matches!(
            push_model.items.first(),
            Some(ContextMenuItem::Header(title))
                if title.as_ref() == "Push origin/feature/awesome"
        ));
    });
}

#[gpui::test]
fn pull_menu_disables_every_pull_mode_without_an_upstream(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(402);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_pull_menu_without_live_upstream",
        std::process::id()
    ));

    let pull_entries = |cx: &mut gpui::VisualTestContext,
                        upstream: Option<gitcomet_core::domain::Upstream>|
     -> Vec<(String, bool, Option<String>)> {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = RepoState::new_opening(
                    repo_id,
                    gitcomet_core::domain::RepoSpec {
                        workdir: workdir.clone(),
                    },
                );
                repo.head_branch = Loadable::Ready("feature/local".to_string());
                repo.branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Branch {
                    name: "feature/local".to_string(),
                    target: CommitId("deadbeef".into()),
                    upstream,
                    divergence: None,
                    publication: Default::default(),
                    committed_at: None,
                }]));
                repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
                    name: "origin".to_string(),
                    url: None,
                    default_branch: None,
                }]));
                repo.remote_branches =
                    Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                        remote: "origin".to_string(),
                        name: "feature/local".to_string(),
                        target: CommitId("deadbeef".into()),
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

        let model = cx
            .update(|_window, app| {
                view.update(app, |this, cx| {
                    this.popover_host.update(cx, |host, cx| {
                        host.context_menu_model(&PopoverKind::PullPicker, cx)
                    })
                })
            })
            .expect("expected pull context menu model");
        model
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    ..
                } => Some((
                    label.to_string(),
                    disabled_reason.is_some(),
                    model.tooltip(ix).map(ToString::to_string),
                )),
                _ => None,
            })
            .collect()
    };

    let pull_modes = [
        "Pull (default)",
        "Pull (fast-forward if possible)",
        "Pull (fast-forward only)",
        "Pull (rebase)",
    ];
    let disabled_labels =
        |entries: &[(String, bool, Option<String>)], disabled: bool| -> Vec<String> {
            entries
                .iter()
                .filter(|(_, is_disabled, _)| *is_disabled == disabled)
                .map(|(label, _, _)| label.clone())
                .collect()
        };
    let pull_tooltips = |entries: &[(String, bool, Option<String>)]| -> Vec<Option<String>> {
        entries
            .iter()
            .filter(|(label, _, _)| pull_modes.contains(&label.as_str()))
            .map(|(_, _, tooltip)| tooltip.clone())
            .collect()
    };
    // The command palette's Pull row, which shares the toolbar button's reason.
    let palette_pull_reason = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let context = view.read(app).command_palette_context(app);
            let entry = crate::view::command_palette::COMMANDS
                .iter()
                .find(|entry| entry.id == crate::view::commands::Command::Pull.id())
                .expect("Pull palette entry");
            crate::view::command_palette::command_unavailable_reason(entry, &context)
        })
    };

    // `origin/feature/local` exists, but it is not the branch's upstream.
    let without_upstream = pull_entries(cx, None);
    assert_eq!(
        disabled_labels(&without_upstream, true),
        pull_modes,
        "every pull mode is disabled while the branch has no upstream"
    );
    let reason = "Set an upstream for this branch first";
    assert_eq!(
        pull_tooltips(&without_upstream),
        vec![Some(reason.to_string()); 4],
        "each disabled pull mode says why"
    );
    assert_eq!(palette_pull_reason(cx), Some(reason));
    assert!(
        disabled_labels(&without_upstream, false)
            .iter()
            .any(|label| label == "Fetch all"),
        "fetching does not need a tracking branch"
    );

    let with_upstream = pull_entries(
        cx,
        Some(gitcomet_core::domain::Upstream {
            remote: "origin".to_string(),
            branch: "feature/local".to_string(),
        }),
    );
    assert_eq!(
        disabled_labels(&with_upstream, true),
        Vec::<String>::new(),
        "a live tracking branch enables every pull mode"
    );
    assert_eq!(pull_tooltips(&with_upstream), vec![None; 4]);
    assert_eq!(palette_pull_reason(cx), None);
    assert!(
        pull_modes
            .iter()
            .all(|mode| with_upstream.iter().any(|(label, _, _)| label == mode))
    );
}

#[gpui::test]
fn local_branch_menu_excludes_pull_merge_and_squash_for_current_branch(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(24);
    let branch_name = "main".to_string();
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_local_branch_menu_current_branch",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
            );
            repo.head_branch = Loadable::Ready(branch_name.clone());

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
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::local(branch_name.clone()),
                        },
                        cx,
                    )
                })
            })
            .expect("expected branch context menu model");

        let has_merge = model.entry_labels().contains(&"Merge");
        let has_pull = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry { label, .. } => label.as_ref() == "Pull into current",
            _ => false,
        });
        let delete_disabled = model.items.iter().any(|item| match item {
            ContextMenuItem::Entry {
                label,
                action,
                disabled_reason,
                ..
            } if label.as_ref() == "Delete branch" => {
                disabled_reason.is_some()
                    && matches!(
                        action.as_ref(),
                        ContextMenuAction::DeleteBranch { repo_id: rid, name }
                            if *rid == repo_id && name == &branch_name
                    )
            }
            _ => false,
        });

        assert!(!has_pull, "expected pull entry to be excluded");
        assert!(!has_merge, "expected merge entry to be excluded");
        assert!(!model.entry_labels().contains(&"Squash into current"));
        assert!(delete_disabled, "expected delete entry to be disabled");
    });
}

#[gpui::test]
fn remote_menu_offers_to_hide_shown_remotes_and_show_hidden_ones(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(23);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_remote_history_menu"),
                },
            );
            repo.remotes = Loadable::Ready(Arc::new(vec![
                web_remote("origin", None),
                web_remote("upstream", None),
            ]));
            crate::view::test_support::hide_remotes_in_history(&mut repo, &["upstream"]);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                for (name, shown, label, eye) in [
                    (
                        "origin",
                        true,
                        "Hide from history graph",
                        "icons/eye_off.svg",
                    ),
                    ("upstream", false, "Show in history graph", "icons/eye.svg"),
                ] {
                    let model = host
                        .context_menu_model(
                            &PopoverKind::remote(
                                repo_id,
                                RemotePopoverKind::Menu {
                                    name: name.to_string(),
                                },
                            ),
                            cx,
                        )
                        .expect("expected a remote menu");
                    let ix = entry_ix(&model, label);
                    let ContextMenuItem::Entry { icon, action, .. } = &model.items[ix] else {
                        unreachable!();
                    };
                    assert_eq!(icon.as_ref().map(|icon| icon.as_ref()), Some(eye), "{name}");
                    assert!(
                        matches!(
                            action.as_ref(),
                            ContextMenuAction::SetHistoryVisibility {
                                repo_id: rid,
                                entries,
                                hidden,
                            } if *rid == repo_id
                                && entries.remotes.iter().eq([name])
                                && entries.branches.is_empty()
                                && *hidden == shown
                        ),
                        "{name}: choosing it flips the remote's visibility"
                    );
                }
            })
        })
    });
}

#[gpui::test]
fn commit_menu_leaves_out_branches_of_remotes_hidden_from_history(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(24);
    let commit_id = CommitId("0123456789abcdef".into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_hidden_remote_refs"),
                },
            );
            repo.tags = Loadable::Ready(Arc::new(Vec::new()));
            repo.remote_branches = Loadable::Ready(Arc::new(
                ["origin", "upstream"]
                    .map(|remote| gitcomet_core::domain::RemoteBranch {
                        remote: remote.to_string(),
                        name: "main".to_string(),
                        target: commit_id.clone(),
                    })
                    .to_vec(),
            ));
            crate::view::test_support::hide_remotes_in_history(&mut repo, &["upstream"]);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    let labels = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(
                    &PopoverKind::CommitMenu {
                        repo_id,
                        commit_id: commit_id.clone(),
                        refs: CommitMenuRefs::All,
                    },
                    cx,
                )
            })
        })
        .expect("expected a commit menu")
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Entry { label, .. } => Some(label.as_ref().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
    });
    assert!(
        labels.contains(&"Remote branch origin/main".to_string()),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label.contains("upstream/main")),
        "{labels:?}"
    );
}

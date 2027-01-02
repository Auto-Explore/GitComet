use super::*;
use crate::view::panels::popover::context_menu::context_menu_shortcut_entry_ix;
use crate::view::panels::tests::{
    app_state_with_repo, opening_repo_state, push_test_state, set_test_file_status,
};
use crate::view::panels::tests::{diff_renderer, wait_for_main_pane_condition};

fn context_menu_entry_disabled(model: &ContextMenuModel, label: &str) -> bool {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry {
                label: entry_label,
                disabled_reason,
                ..
            } if entry_label.as_ref() == label => Some(disabled_reason.is_some()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected `{label}` context menu entry"))
}

fn assert_disabled_reason(model: &ContextMenuModel, label: &str, reason: &str) {
    let ix = model
        .items
        .iter()
        .position(|item| match item {
            ContextMenuItem::Entry { label: name, .. } => name.as_ref() == label,
            _ => false,
        })
        .unwrap_or_else(|| panic!("expected '{label}' context menu entry"));
    assert!(!model.is_selectable(ix), "{label}");
    assert_eq!(
        model.tooltip(ix).map(AsRef::as_ref),
        Some(reason),
        "{label}"
    );
}

fn context_menu_has_entry(model: &ContextMenuModel, label: &str) -> bool {
    model.items.iter().any(|item| {
        matches!(
            item,
            ContextMenuItem::Entry {
                label: entry_label,
                ..
            } if entry_label.as_ref() == label
        )
    })
}

fn commit_menu_test_repo(repo_id: RepoId, commit_id: &CommitId) -> RepoState {
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_menu",
        std::process::id()
    ));
    let mut repo = RepoState::new_opening(repo_id, gitcomet_core::domain::RepoSpec { workdir });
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
    repo.tags = Loadable::Ready(Arc::new(vec![]));
    repo.rebase_in_progress = Loadable::Ready(false);
    repo.sequencer_state = Loadable::Ready(gitcomet_core::services::SequencerState::None);
    repo.merge_commit_message = Loadable::Ready(None);
    repo
}

#[gpui::test]
fn commit_menu_has_add_tag_entry(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        let add_tag_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Add tag" => {
                Some((**action).clone())
            }
            _ => None,
        });

        let add_tag_ix = model
            .items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    ContextMenuItem::Entry { label, .. } if label.as_ref() == "Add tag"
                )
            })
            .expect("expected Add tag context menu entry");
        assert!(!context_menu_entry_disabled(&model, "Add tag"));
        assert!(model.tooltip(add_tag_ix).is_none());

        let Some(ContextMenuAction::OpenPopover { kind }) = add_tag_action else {
            panic!("expected Add tag to open a popover");
        };

        let PopoverKind::CreateTagPrompt {
            repo_id: rid,
            target,
        } = kind
        else {
            panic!("expected Add tag to open CreateTagPrompt");
        };

        assert_eq!(rid, repo_id);
        assert_eq!(target, commit_id.as_ref().to_string());
    });
}

#[gpui::test]
fn commit_menu_disables_add_tag_when_history_tags_are_hidden(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            let mut state = app_state_with_repo(repo, repo_id);
            Arc::make_mut(&mut state).git_log_settings.show_history_tags = false;
            push_test_state(this, state, cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        let add_tag_ix = model
            .items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    ContextMenuItem::Entry { label, .. } if label.as_ref() == "Add tag"
                )
            })
            .expect("expected Add tag context menu entry");

        assert!(context_menu_entry_disabled(&model, "Add tag"));
        assert_eq!(context_menu_shortcut_entry_ix(&model, "T"), None);
        assert_eq!(
            model.tooltip(add_tag_ix).map(|t| t.as_ref()),
            Some("Enable “Show tags in history view” in Global Settings > Git log to add tags.")
        );
    });
}

#[gpui::test]
fn commit_menu_cherry_pick_action_opens_confirm_popover(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.commit_mainline = Some(2);
                host.context_menu_activate_action(
                    ContextMenuAction::CherryPickCommit {
                        repo_id,
                        commit_id: commit_id.clone(),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    host.popover_kind_for_tests(),
                    Some(PopoverKind::CherryPickCommitConfirm {
                        repo_id,
                        commit_id: commit_id.clone()
                    })
                );
                assert_eq!(
                    host.commit_mainline, None,
                    "opening a single cherry-pick must not reuse an earlier parent choice"
                );
            });
        });
    });
}

#[gpui::test]
fn commit_menu_revert_action_opens_confirm_popover(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.commit_mainline = Some(2);
                host.context_menu_activate_action(
                    ContextMenuAction::RevertCommit {
                        repo_id,
                        commit_id: commit_id.clone(),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    host.popover_kind_for_tests(),
                    Some(PopoverKind::RevertCommitConfirm {
                        repo_id,
                        commit_id: commit_id.clone()
                    }),
                    "revert confirms first instead of dispatching immediately"
                );
                assert_eq!(
                    host.commit_mainline, None,
                    "opening a revert must not reuse an earlier parent choice"
                );
            });
        });
    });
}

#[gpui::test]
fn revert_confirm_keeps_and_restores_the_commit_menu_invoker_focus(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|window, app| {
        let invoker = app.focus_handle();
        window.focus(&invoker, app);
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::CommitMenu {
                        repo_id,
                        commit_id: commit_id.clone(),
                        refs: CommitMenuRefs::All,
                    },
                    gpui::point(gpui::px(0.0), gpui::px(0.0)),
                    window,
                    cx,
                );
                host.context_menu_activate_action(
                    ContextMenuAction::RevertCommit {
                        repo_id,
                        commit_id: commit_id.clone(),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    host.menu_invoker_focus.as_ref(),
                    Some(&invoker),
                    "the dialog must remember what the commit menu was opened from"
                );
                host.dismiss_prompt_popover(window, cx);
            });
        });
        assert!(
            invoker.is_focused(window),
            "closing the dialog restores focus"
        );
    });
}

#[gpui::test]
fn commit_menu_hides_cherry_pick_for_current_head(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.detached_head_commit = Some(commit_id.clone());
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        assert!(!context_menu_has_entry(&model, "Cherry-pick"));
    });
}

#[gpui::test]
fn commit_menu_disables_cherry_pick_when_local_operation_in_progress(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(1);
    let commit_id = CommitId("deadbeefdeadbeef".into());

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.local_actions_in_flight = 1;
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        assert!(context_menu_entry_disabled(&model, "Cherry-pick"));
    });
}

#[gpui::test]
fn commit_menu_disables_merge_when_repository_is_busy(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(11);
    let commit_id = CommitId("deadbeefdeadbeef".into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.head_branch = Loadable::Ready("main".to_string());
            repo.local_actions_in_flight = 1;
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        assert!(context_menu_entry_disabled(
            model.submenu("Merge"),
            "Merge deadbeef into main"
        ));
        let index = model
            .items
            .iter()
            .position(|item| matches!(item, ContextMenuItem::Submenu { label, .. } if label.as_ref() == "Merge"))
            .unwrap();
        let reason = "Wait for the current Git operation to finish.";
        assert_eq!(model.tooltip(index).map(AsRef::as_ref), Some(reason));
        let menu = model.submenu("Merge");
        for (index, item) in menu.items.iter().enumerate() {
            if matches!(item, ContextMenuItem::Entry { .. }) {
                assert_eq!(menu.tooltip(index).map(AsRef::as_ref), Some(reason));
            }
        }
    });
}

#[gpui::test]
fn detached_head_commit_menu_names_head_as_merge_destination(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(12);
    let commit_id = CommitId("deadbeefdeadbeef".into());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.head_branch = Loadable::Ready("HEAD".to_string());
            repo.detached_head_commit = Some(CommitId("cafebabecafebabe".into()));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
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
            .expect("expected commit context menu model");

        assert!(context_menu_has_entry(
            model.submenu("Merge"),
            "Merge deadbeef into HEAD"
        ));
        assert!(context_menu_has_entry(
            model.submenu("Merge"),
            "Merge deadbeef (no fast-forward) into HEAD"
        ));
        assert!(context_menu_has_entry(
            model.submenu("Rebase"),
            "Rebase HEAD onto deadbeef"
        ));
    });
}

#[gpui::test]
fn commit_file_menu_has_open_file_entries(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(2);
    let commit_id = CommitId("deadbeefdeadbeef".into());
    let path = std::path::PathBuf::from("src/main.rs");
    let old_path = std::path::PathBuf::from("src/old.rs");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = commit_menu_test_repo(repo_id, &commit_id);
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::ChangeFileMenu {
                            repo_id,
                            target: gitcomet_core::domain::DiffTarget::commit(
                                commit_id.clone(),
                                path.clone(),
                            )
                            .with_old_path(Some(old_path.clone())),
                            kind: gitcomet_core::domain::FileStatusKind::Renamed,
                            is_submodule: false,
                        },
                        cx,
                    )
                })
            })
            .expect("expected commit file context menu model");

        assert!(!context_menu_entry_disabled(
            &model,
            "View diff in external tool"
        ));
        let ContextMenuAction::LaunchDifftool {
            repo_id: id,
            target,
            kind: gitcomet_core::domain::FileStatusKind::Renamed,
        } = context_menu_action_for(&model, "View diff in external tool")
        else {
            panic!("expected an external diff action");
        };
        assert_eq!(id, repo_id);
        assert_eq!(target, DiffTarget::commit(commit_id.clone(), path.clone()));
        assert_eq!(target.old_file_path(), Some(old_path.as_path()));

        // The row's click opens the diff, with its rename source; the menu
        // does not repeat it.
        assert!(!model.items.iter().any(|item| matches!(
            item,
            ContextMenuItem::Entry { action, .. }
                if matches!(action.as_ref(), ContextMenuAction::SelectDiff { .. })
        )));

        let open_file_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Open file" => {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_file_action {
            Some(ContextMenuAction::OpenFile {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file entry with OpenFile action"),
        }

        let open_location_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Open file location" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_location_action {
            Some(ContextMenuAction::OpenFileLocation {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file location entry with OpenFileLocation action"),
        }
    });
}

#[gpui::test]
fn status_file_menu_has_open_file_entries(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(3);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_open_file",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("a.txt");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                path.clone(),
                gitcomet_core::domain::FileStatusKind::Modified,
                DiffArea::Unstaged,
            );
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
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

        assert!(!context_menu_entry_disabled(&model, "View diff in external tool"));
        assert!(matches!(
            context_menu_action_for(&model, "View diff in external tool"),
            ContextMenuAction::LaunchDifftool { repo_id: id, target, kind: gitcomet_core::domain::FileStatusKind::Modified }
                if id == repo_id && target == DiffTarget::working_tree(path.clone(), DiffArea::Unstaged)
        ));

        let open_file_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Open file" => {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_file_action {
            Some(ContextMenuAction::OpenFile {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file entry with OpenFile action"),
        }

        let open_location_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Open file location" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_location_action {
            Some(ContextMenuAction::OpenFileLocation {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file location entry with OpenFileLocation action"),
        }
    });
}

#[gpui::test]
fn unopened_submodule_menus_disable_open_in_code_editor(cx: &mut gpui::TestAppContext) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(Some(
        gitcomet_state::session::ExternalCodeEditorSetting::Custom {
            executable: std::path::PathBuf::from("/usr/bin/editor"),
            arguments: None,
        },
    ));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(4);
    let commit_id = CommitId("baadf00dbaadf00d".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_unopened_submodule_editor_menu",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("vendor/lib");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            repo.history_state.commit_details = Loadable::Ready(
                gitcomet_core::domain::CommitDetails {
                    id: commit_id.clone(),
                    message: "Submodule update".into(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: String::new(),
                    committed_at_unix: 0,
                    parent_ids: Vec::new(),
                    files: vec![
                        gitcomet_core::domain::CommitFileChange::new(
                            path.clone(),
                            gitcomet_core::domain::FileStatusKind::Modified,
                        )
                        .with_submodule(true),
                    ],
                }
                .into(),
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
            repo.submodules = Loadable::Ready(
                vec![gitcomet_core::domain::Submodule {
                    path: path.clone(),
                    recorded_head: CommitId("1111111111111111".into()),
                    checked_out_head: None,
                    status: gitcomet_core::domain::SubmoduleStatus::NotInitialized,
                    branch: None,
                    url: None,
                    nested: false,
                    sync: None,
                }]
                .into(),
            );

            let state = app_state_with_repo(repo, repo_id);
            this.state = Arc::clone(&state);
            push_test_state(this, state, cx);
            cx.notify();
        });
    });

    cx.update(|_window, app| {
        let commit_model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::ChangeFileMenu {
                            repo_id,
                            target: gitcomet_core::domain::DiffTarget::commit(
                                commit_id.clone(),
                                path.clone(),
                            ),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            is_submodule: true,
                        },
                        cx,
                    )
                })
            })
            .expect("expected commit file context menu model");
        assert!(context_menu_entry_disabled(&commit_model, "Open submodule"));
        assert!(context_menu_entry_disabled(
            &commit_model,
            "Open in code editor"
        ));

        let status_model = view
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
        assert!(context_menu_entry_disabled(&status_model, "Open submodule"));
        assert!(context_menu_entry_disabled(
            &status_model,
            "Open in code editor"
        ));
    });
}

#[gpui::test]
fn status_file_menu_copy_path_uses_os_native_separators(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(33);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_copy_path_native",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("crates/gitcomet-ui-gpui/src/smoke_tests.rs");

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

        let copy_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Copy absolute path" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });

        let mut expected = workdir.clone();
        expected.push("crates");
        expected.push("gitcomet-ui-gpui");
        expected.push("src");
        expected.push("smoke_tests.rs");

        match copy_action {
            Some(ContextMenuAction::CopyText {
                subject: "Absolute path",
                text,
            }) => {
                assert_eq!(text, expected.display().to_string());
                #[cfg(target_os = "windows")]
                assert!(
                    !text.contains('/'),
                    "copy-path text should use Windows separators only: {text}"
                );
            }
            _ => panic!("expected Copy absolute path entry with CopyText action"),
        }
    });
}

#[gpui::test]
fn commit_file_menu_copy_path_uses_os_native_separators(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(34);
    let commit_id = CommitId("beadbeadbeadbead".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_menu_copy_path_native",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("crates/gitcomet-ui-gpui/src/smoke_tests.rs");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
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
                        &PopoverKind::ChangeFileMenu {
                            repo_id,
                            target: gitcomet_core::domain::DiffTarget::commit(
                                commit_id.clone(),
                                path.clone(),
                            ),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            is_submodule: false,
                        },
                        cx,
                    )
                })
            })
            .expect("expected commit file context menu model");

        let copy_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Copy absolute path" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });

        let mut expected = workdir.clone();
        expected.push("crates");
        expected.push("gitcomet-ui-gpui");
        expected.push("src");
        expected.push("smoke_tests.rs");

        match copy_action {
            Some(ContextMenuAction::CopyText {
                subject: "Absolute path",
                text,
            }) => {
                assert_eq!(text, expected.display().to_string());
                #[cfg(target_os = "windows")]
                assert!(
                    !text.contains('/'),
                    "copy-path text should use Windows separators only: {text}"
                );
            }
            _ => panic!("expected Copy absolute path entry with CopyText action"),
        }
    });
}

#[gpui::test]
fn commit_file_menu_copy_path_requires_a_completed_right_click(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(35);
    let commit_id = CommitId("feedfacefeedface".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_commit_menu_copy_path_right_release",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("crates/gitcomet-ui-gpui/src/smoke_tests.rs");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: workdir.clone(),
                },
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

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("initial".to_string()));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::ChangeFileMenu {
                        repo_id,
                        target: gitcomet_core::domain::DiffTarget::commit(
                            commit_id.clone(),
                            path.clone(),
                        ),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        is_submodule: false,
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

    let copy_bounds = cx
        .debug_bounds("context_menu_copy_absolute_path")
        .expect("expected Copy absolute path context menu row");
    let copy_center = copy_bounds.center();

    cx.simulate_mouse_move(
        copy_center,
        Some(gpui::MouseButton::Right),
        gpui::Modifiers::default(),
    );
    cx.simulate_event(gpui::MouseUpEvent {
        position: copy_center,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Right,
        click_count: 1,
    });

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("initial".into()),
        "a release without an entry press must not copy"
    );
    assert!(cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .toasts_for_tests(app)
            .is_empty()
    }));
    cx.simulate_mouse_down(
        copy_center,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        copy_center,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );

    let mut expected = workdir.clone();
    expected.push("crates");
    expected.push("gitcomet-ui-gpui");
    expected.push("src");
    expected.push("smoke_tests.rs");

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected.display().to_string())
    );
    let notices = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert_eq!(
        notices,
        [(
            components::ToastKind::Success,
            "Absolute path copied to clipboard".to_owned()
        )]
    );
}

#[gpui::test]
fn status_file_menu_copy_path_requires_a_completed_right_click(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(36);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_status_menu_copy_path_right_release",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("crates/gitcomet-ui-gpui/src/smoke_tests.rs");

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

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("initial".to_string()));

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::StatusFileMenu {
                        repo_id,
                        area: DiffArea::Unstaged,
                        path: path.clone(),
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

    let copy_bounds = cx
        .debug_bounds("context_menu_copy_absolute_path")
        .expect("expected Copy absolute path context menu row");
    let copy_center = copy_bounds.center();

    cx.simulate_mouse_move(
        copy_center,
        Some(gpui::MouseButton::Right),
        gpui::Modifiers::default(),
    );
    cx.simulate_event(gpui::MouseUpEvent {
        position: copy_center,
        modifiers: gpui::Modifiers::default(),
        button: gpui::MouseButton::Right,
        click_count: 1,
    });

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("initial".into()),
        "a release without an entry press must not copy"
    );
    assert!(cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .toasts_for_tests(app)
            .is_empty()
    }));
    cx.simulate_mouse_down(
        copy_center,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        copy_center,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );

    let mut expected = workdir.clone();
    expected.push("crates");
    expected.push("gitcomet-ui-gpui");
    expected.push("src");
    expected.push("smoke_tests.rs");

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected.display().to_string())
    );
    let notices = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert_eq!(
        notices,
        [(
            components::ToastKind::Success,
            "Absolute path copied to clipboard".to_owned()
        )]
    );
}

#[gpui::test]
fn diff_editor_menu_has_open_file_entries(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(4);
    let path = std::path::PathBuf::from("a.txt");

    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(
                        &PopoverKind::DiffEditorMenu {
                            context_actions: Vec::new(),
                            repo_id: Some(repo_id),
                            area: DiffArea::Unstaged,
                            path: Some(path.clone()),
                            hunk_patch: None,
                            hunks_count: 0,
                            lines_patch: None,
                            discard_lines_patch: None,
                            lines_count: 0,
                            copy_text: Some("x".to_string()),
                            copy_target: None,
                        },
                        cx,
                    )
                })
            })
            .expect("expected diff editor context menu model");

        let open_file_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Open file" => {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_file_action {
            Some(ContextMenuAction::OpenFile {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file entry with OpenFile action"),
        }

        let open_location_action = model.items.iter().find_map(|item| match item {
            ContextMenuItem::Entry { label, action, .. }
                if label.as_ref() == "Open file location" =>
            {
                Some((**action).clone())
            }
            _ => None,
        });
        match open_location_action {
            Some(ContextMenuAction::OpenFileLocation {
                repo_id: rid,
                path: p,
            }) => {
                assert_eq!(rid, repo_id);
                assert_eq!(p, path);
            }
            _ => panic!("expected Open file location entry with OpenFileLocation action"),
        }
    });
}

#[gpui::test]
fn diff_editor_menu_opens_file_history_for_a_repository_file(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(4);
    let path = std::path::PathBuf::from("src/a.txt");
    let menu =
        |repo_id: Option<RepoId>, path: Option<std::path::PathBuf>| PopoverKind::DiffEditorMenu {
            context_actions: Vec::new(),
            repo_id,
            area: DiffArea::Unstaged,
            path,
            hunk_patch: None,
            hunks_count: 0,
            lines_patch: None,
            discard_lines_patch: None,
            lines_count: 0,
            copy_text: Some("x".to_string()),
            copy_target: None,
        };

    let models = cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                [
                    menu(Some(repo_id), Some(path.clone())),
                    menu(None, Some(path.clone())),
                    menu(Some(repo_id), None),
                ]
                .map(|kind| {
                    host.context_menu_model(&kind, cx)
                        .expect("diff editor menu")
                })
            })
        })
    });

    let [file, snapshot, no_path] = models;
    assert!(matches!(
        context_menu_action_for(&file, "File history"),
        ContextMenuAction::OpenFileHistory { repo_id: rid, subject } if rid == repo_id && subject == gitcomet_core::domain::HistorySubject::File(path)
    ));
    let labels = file.entry_labels();
    let history = labels.iter().position(|label| *label == "File history");
    let open = labels.iter().rposition(|label| label.starts_with("Open "));
    assert_eq!(
        history,
        open.map(|ix| ix + 1),
        "after the file's Open entries"
    );
    for (model, what) in [(snapshot, "a snapshot"), (no_path, "a diff with no file")] {
        assert!(
            !model.entry_labels().contains(&"File history"),
            "{what} has no file history"
        );
    }
}

#[gpui::test]
fn file_preview_context_menu_matches_diff_editor_actions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(44);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_preview_context_menu",
        std::process::id()
    ));
    let path = std::path::PathBuf::from("added.txt");
    std::fs::create_dir_all(&workdir).expect("create preview test workdir");
    std::fs::write(workdir.join(&path), "alpha\nbeta\n").expect("write preview test file");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                path.clone(),
                gitcomet_core::domain::FileStatusKind::Added,
                DiffArea::Staged,
            );
            repo.diff_state.diff_file = Loadable::Error(
                "materialized diff_file should not be consulted for file preview".into(),
            );
            repo.diff_state.diff_preview_text_file = Loadable::Ready(Some(Arc::new(
                gitcomet_core::domain::DiffPreviewTextFile::new(
                    workdir.join(&path),
                    gitcomet_core::domain::DiffPreviewTextSide::New,
                ),
            )));
            repo.diff_state.diff_state_rev = repo.diff_state.diff_state_rev.wrapping_add(1);

            let next_state = app_state_with_repo(repo, repo_id);
            push_test_state(this, next_state, cx);
        });
    });

    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });

    wait_for_main_pane_condition(
        cx,
        &view,
        "file preview ready before opening preview context menu",
        |pane| matches!(pane.worktree_preview, Loadable::Ready(3)),
        |pane| {
            format!(
                "preview={:?} preview_path={:?} source_path={:?}",
                pane.worktree_preview,
                pane.worktree_preview_path,
                pane.worktree_preview_source_path
            )
        },
    );

    cx.update(|window, app| {
        let diff_renderer = view.read(app).diff_renderer.clone();
        diff_renderer.update(app, |pane, cx| {
            pane.open_diff_editor_context_menu(
                1,
                DiffTextRegion::Inline,
                point(px(24.0), px(24.0)),
                window,
                cx,
            );
        });
    });

    // Flush deferred popover open from DiffRenderer::open_popover_at.
    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let Some(popover_kind) = host.popover.clone() else {
                    panic!("expected file preview right-click to open a context menu");
                };

                match &popover_kind {
                    PopoverKind::DiffEditorMenu {
                        repo_id: rid,
                        area,
                        path: menu_path,
                        copy_text,
                        ..
                    } => {
                        assert_eq!(*rid, Some(repo_id));
                        assert_eq!(*area, DiffArea::Staged);
                        assert_eq!(menu_path, &Some(path.clone()));
                        assert_eq!(copy_text, &Some("beta".to_string()));
                    }
                    _ => panic!("expected DiffEditorMenu popover for file preview"),
                }

                let model = host
                    .context_menu_model(&popover_kind, cx)
                    .expect("expected diff editor menu model");

                assert!(host.menu_edit_enabled(cx));
                for action in ["Unstage line", "Unstage hunk"] {
                    assert_disabled_reason(
                        &model,
                        action,
                        "Whole-file previews do not support line or hunk actions.",
                    );
                }
                let labels: Vec<String> = model
                    .entry_labels()
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                for expected in [
                    "Unstage line",
                    "Unstage hunk",
                    "Open file",
                    "Open file location",
                    "Copy",
                ] {
                    assert!(
                        labels.iter().any(|label| label == expected),
                        "expected {expected} entry in preview context menu"
                    );
                }

                let open_file_action = model.items.iter().find_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. }
                        if label.as_ref() == "Open file" =>
                    {
                        Some((**action).clone())
                    }
                    _ => None,
                });
                match open_file_action {
                    Some(ContextMenuAction::OpenFile {
                        repo_id: rid,
                        path: p,
                    }) => {
                        assert_eq!(rid, repo_id);
                        assert_eq!(p, path);
                    }
                    _ => panic!("expected Open file action in preview context menu"),
                }

                let copy_action = model.items.iter().find_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. } if label.as_ref() == "Copy" => {
                        Some((**action).clone())
                    }
                    _ => None,
                });
                match copy_action {
                    Some(ContextMenuAction::CopyDiffSelection { text }) => {
                        assert_eq!(text, "beta");
                    }
                    _ => panic!("expected Copy action in preview context menu"),
                }
            });
        });
    });
}

pub(super) fn context_menu_action_for(model: &ContextMenuModel, label: &str) -> ContextMenuAction {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry {
                label: entry_label,
                action,
                ..
            } if entry_label.as_ref() == label => Some((**action).clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected `{label}` context menu entry"))
}

/// Builds a repo whose file browser holds `src/` (with `src/a.rs` inside it) and
/// returns the folder menu's model for `src`.
fn file_browser_folder_menu_model(
    cx: &mut gpui::TestAppContext,
    configure: impl FnOnce(&mut RepoState),
) -> ContextMenuModel {
    file_browser_menu_model(cx, "src", true, |state| configure(&mut state.repos[0]))
}

/// The file-browser menu for `path` (`""` is the listing's root) over the
/// `src/` + `src/a.rs` fixture; `configure` adjusts the state before it is built.
fn file_browser_menu_model(
    cx: &mut gpui::TestAppContext,
    path: &str,
    is_dir: bool,
    configure: impl FnOnce(&mut AppState),
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(71);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_file_browser_folder_menu",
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
            repo.file_browser.entries = Loadable::Ready(Arc::new(vec![
                gitcomet_core::domain::FileEntry {
                    name: "src".to_string(),
                    path: Arc::new(std::path::PathBuf::from("src")),
                    kind: gitcomet_core::domain::FileEntryKind::Directory,
                    depth: 0,
                    ignored: false,
                },
                gitcomet_core::domain::FileEntry {
                    name: "a.rs".to_string(),
                    path: Arc::new(std::path::PathBuf::from("src/a.rs")),
                    kind: gitcomet_core::domain::FileEntryKind::File,
                    depth: 1,
                    ignored: false,
                },
            ]));

            let mut state = AppState {
                repos: vec![repo],
                active_repo: Some(repo_id),
                ..AppState::test_default()
            };
            configure(&mut state);
            let state = Arc::new(state);
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
            cx.notify();
        });
    });

    let path = std::path::PathBuf::from(path);
    let kind = if is_dir {
        let is_expanded = cx.update(|_, app| {
            let browser = &view.read(app).state.repos[0].file_browser;
            !browser.search_query.trim().is_empty() || browser.expanded_dirs.contains(&path)
        });
        PopoverKind::FileBrowserFolderMenu {
            repo_id,
            path,
            is_expanded,
        }
    } else {
        PopoverKind::FileBrowserFileMenu { repo_id, path }
    };
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&kind, cx))
        })
        .expect("expected a file browser context menu model")
    })
}

/// Entry labels in menu order, with `—` for each separator.
fn menu_outline(model: &ContextMenuModel) -> Vec<String> {
    model
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Entry { label, .. } => Some(label.to_string()),
            ContextMenuItem::Separator => Some("—".to_string()),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn file_browser_file_menu_groups_working_tree_actions_in_order(cx: &mut gpui::TestAppContext) {
    let model = file_browser_menu_model(cx, "src/a.rs", false, |_state| {});

    assert_eq!(
        menu_outline(&model),
        [
            "Open",
            "Edit file",
            "—",
            "New file",
            "New folder",
            "—",
            "Cut",
            "Copy",
            "Paste",
            "Duplicate",
            "—",
            "Rename",
            "Add to .gitignore",
            "—",
            "Open file",
            "Open file location",
            "File history",
            "Copy absolute path",
            "Copy relative path",
            "—",
            "Trash",
            "Delete permanently",
            "—",
            "Undo",
            "Redo",
        ]
    );
}

#[gpui::test]
fn file_browser_folder_menu_groups_working_tree_actions_in_order(cx: &mut gpui::TestAppContext) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(None);
    let model = file_browser_menu_model(cx, "src", true, |_state| {});

    assert_eq!(
        menu_outline(&model),
        [
            "Expand",
            "Expand all under here",
            "Collapse all under here",
            "—",
            "New file",
            "New folder",
            "—",
            "Cut",
            "Copy",
            "Paste",
            "Duplicate",
            "—",
            "Rename",
            "Add to .gitignore",
            "—",
            "Open folder location",
            "Folder history",
            "Copy absolute path",
            "Copy relative path",
            "—",
            "Trash",
            "Delete permanently",
            "—",
            "Undo",
            "Redo",
        ]
    );
}

/// The root (empty space below the rows) can only receive new items and
/// pastes; its tree toggles and relative path would do nothing.
#[gpui::test]
fn file_browser_root_menu_offers_create_paste_locations_and_history_only(
    cx: &mut gpui::TestAppContext,
) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(None);
    let model = file_browser_menu_model(cx, "", true, |_state| {});

    assert_eq!(
        menu_outline(&model),
        [
            "New file",
            "New folder",
            "—",
            "Paste",
            "—",
            "Open folder location",
            "Copy absolute path",
            "—",
            "Undo",
            "Redo",
        ]
    );
}

#[gpui::test]
fn file_browser_file_menu_for_a_commit_source_has_no_explorer_groups(
    cx: &mut gpui::TestAppContext,
) {
    let model = file_browser_menu_model(cx, "src/a.rs", false, |state| {
        state.repos[0].file_browser.source =
            gitcomet_core::domain::FileSource::Commit(CommitId("abc123".into()));
    });

    assert_eq!(
        menu_outline(&model),
        [
            "Open",
            "Edit file",
            "—",
            "File history",
            "Copy absolute path",
            "Copy relative path",
        ]
    );
}

#[gpui::test]
fn explorer_entries_carry_icons_and_platform_shortcuts(cx: &mut gpui::TestAppContext) {
    use crate::kit::components::{Shortcut, secondary_shortcut};

    let model = file_browser_menu_model(cx, "src/a.rs", false, |_state| {});
    let entry = |label: &str| {
        model
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry {
                    label: entry_label,
                    icon,
                    shortcut,
                    ..
                } if entry_label.as_ref() == label => Some((icon.clone(), shortcut.clone())),
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected `{label}` context menu entry"))
    };
    let redo = Shortcut::Platform {
        macos: "Cmd+Shift+Z",
        other: "Ctrl+Y",
    }
    .label();
    let expected: [(&str, &str, Option<String>); 13] = [
        ("New file", "icons/file_plus.svg", None),
        ("New folder", "icons/folder_plus.svg", None),
        ("Cut", "icons/scissors.svg", Some(secondary_shortcut("X"))),
        ("Copy", "icons/copy.svg", Some(secondary_shortcut("C"))),
        (
            "Paste",
            "icons/clipboard_paste.svg",
            Some(secondary_shortcut("V")),
        ),
        (
            "Duplicate",
            "icons/copy_plus.svg",
            Some(secondary_shortcut("D")),
        ),
        ("Rename", "icons/pencil.svg", Some("F2".to_string())),
        ("Add to .gitignore", "icons/eye_off.svg", None),
        ("Trash", "icons/trash.svg", Some("Delete".to_string())),
        (
            "Delete permanently",
            "icons/trash.svg",
            Some("Shift+Delete".to_string()),
        ),
        ("Undo", "icons/undo.svg", Some(secondary_shortcut("Z"))),
        ("Redo", "icons/redo.svg", redo),
        ("File history", "icons/history.svg", None),
    ];
    for (label, icon, shortcut) in expected {
        let (actual_icon, actual_shortcut) = entry(label);
        assert_eq!(actual_icon.as_deref(), Some(icon), "{label} icon");
        assert_eq!(
            actual_shortcut.as_ref().map(|s| s.to_string()),
            shortcut,
            "{label} shortcut"
        );
    }

    // The menu's single-key mnemonic is the shortcut's last part, so `c` copies
    // the row here rather than its relative path, and Undo keeps `z`.
    let ix_of = |label: &str| {
        model.items.iter().position(|item| {
            matches!(item, ContextMenuItem::Entry { label: entry_label, .. }
                if entry_label.as_ref() == label)
        })
    };
    assert_eq!(context_menu_shortcut_entry_ix(&model, "c"), ix_of("Copy"));
    assert_eq!(context_menu_shortcut_entry_ix(&model, "x"), ix_of("Cut"));
}

#[gpui::test]
fn explorer_undo_redo_disabled_states_follow_filesystem_availability(
    cx: &mut gpui::TestAppContext,
) {
    let unavailable = file_browser_menu_model(cx, "src/a.rs", false, |_state| {});
    assert!(context_menu_entry_disabled(&unavailable, "Undo"));
    assert!(context_menu_entry_disabled(&unavailable, "Redo"));

    let available = file_browser_menu_model(cx, "src/a.rs", false, |state| {
        state.filesystem.undo_available = true;
        state.filesystem.redo_available = true;
    });
    assert!(!context_menu_entry_disabled(&available, "Undo"));
    assert!(!context_menu_entry_disabled(&available, "Redo"));
}

/// Rename acts on one item; a multi-selection disables it rather than hiding it.
#[gpui::test]
fn explorer_rename_is_disabled_for_a_multi_selection(cx: &mut gpui::TestAppContext) {
    let model = file_browser_menu_model(cx, "src/a.rs", false, |state| {
        let selection = &mut state.repos[0].file_browser.selection.paths;
        selection.insert(std::path::PathBuf::from("src/a.rs"));
        selection.insert(std::path::PathBuf::from("src"));
    });

    assert!(context_menu_entry_disabled(&model, "Rename"));
    assert!(!context_menu_entry_disabled(&model, "Cut"));
}

#[gpui::test]
fn file_browser_folder_menu_offers_tree_os_and_copy_actions(cx: &mut gpui::TestAppContext) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(Some(
        gitcomet_state::session::ExternalCodeEditorSetting::Custom {
            executable: std::path::PathBuf::from("/usr/bin/editor"),
            arguments: None,
        },
    ));
    let model = file_browser_folder_menu_model(cx, |_repo| {});

    assert!(matches!(
        model.items.first(),
        Some(ContextMenuItem::Entry { .. })
    ));
    assert!(
        !model
            .items
            .iter()
            .any(|item| matches!(item, ContextMenuItem::Header(_) | ContextMenuItem::Label(_)))
    );

    // A collapsed folder's toggle says what activating it will do.
    assert!(context_menu_has_entry(&model, "Expand"));
    assert!(!context_menu_has_entry(&model, "Collapse"));
    assert!(context_menu_has_entry(&model, "Expand all under here"));
    assert!(context_menu_has_entry(&model, "Collapse all under here"));
    assert!(context_menu_has_entry(&model, "Open folder location"));
    assert!(context_menu_has_entry(&model, "Open in code editor"));
    assert!(context_menu_has_entry(&model, "Copy absolute path"));
    assert!(context_menu_has_entry(&model, "Copy relative path"));

    match context_menu_action_for(&model, "Expand") {
        ContextMenuAction::ToggleFileBrowserDir { path, .. } => {
            assert_eq!(path, std::path::PathBuf::from("src"));
        }
        _ => panic!("expected a ToggleFileBrowserDir action"),
    }
    match context_menu_action_for(&model, "Expand all under here") {
        ContextMenuAction::SetFileBrowserDirExpandedRecursive { expanded, .. } => {
            assert!(expanded);
        }
        _ => panic!("expected a recursive expand action"),
    }
    match context_menu_action_for(&model, "Collapse all under here") {
        ContextMenuAction::SetFileBrowserDirExpandedRecursive { expanded, .. } => {
            assert!(!expanded);
        }
        _ => panic!("expected a recursive collapse action"),
    }
}

#[gpui::test]
fn file_browser_folder_menu_toggle_label_follows_expanded_state(cx: &mut gpui::TestAppContext) {
    let model = file_browser_folder_menu_model(cx, |repo| {
        repo.file_browser
            .expanded_dirs
            .insert(Arc::new(std::path::PathBuf::from("src")));
    });

    assert!(context_menu_has_entry(&model, "Collapse"));
    assert!(
        !context_menu_has_entry(&model, "Expand"),
        "an open folder must not offer to open again"
    );
}

#[gpui::test]
fn file_browser_folder_menu_toggles_the_result_folder_without_recursive_changes(
    cx: &mut gpui::TestAppContext,
) {
    let model = file_browser_folder_menu_model(cx, |repo| {
        repo.file_browser.search_query = "a.rs".to_string();
    });

    assert!(!context_menu_entry_disabled(&model, "Collapse"));
    assert!(context_menu_entry_disabled(&model, "Expand all under here"));
    assert!(context_menu_entry_disabled(
        &model,
        "Collapse all under here"
    ));
    // The copy entries do not depend on the tree's shape, so they stay live.
    assert!(!context_menu_entry_disabled(&model, "Copy absolute path"));
    assert!(!context_menu_entry_disabled(&model, "Copy relative path"));
}

/// A folder listed from a commit has no guaranteed counterpart on disk, so the
/// OS actions drop out — the same line the file menu draws.
#[gpui::test]
fn file_browser_folder_menu_hides_os_actions_for_a_commit_source(cx: &mut gpui::TestAppContext) {
    let model = file_browser_folder_menu_model(cx, |repo| {
        repo.file_browser.source =
            gitcomet_core::domain::FileSource::Commit(CommitId("abc123".into()));
    });

    assert!(!context_menu_has_entry(&model, "Open folder location"));
    assert!(!context_menu_has_entry(&model, "Open in code editor"));
    assert!(context_menu_has_entry(&model, "Expand"));
    assert!(context_menu_has_entry(&model, "Copy absolute path"));
    assert!(context_menu_has_entry(&model, "Copy relative path"));
}

/// `HEAD` need not reach the commit being browsed. A bare repository browses
/// `HEAD` itself by its commit.
#[gpui::test]
fn file_browser_folder_history_starts_at_the_browsed_commit(cx: &mut gpui::TestAppContext) {
    let browsed = CommitId("abc123".into());
    let source = gitcomet_core::domain::FileSource::Commit(browsed.clone());
    for (bare, source, from) in [
        (false, None, None),
        (false, Some(source.clone()), Some(browsed.clone())),
        (true, Some(source), None),
    ] {
        let model = file_browser_folder_menu_model(cx, |repo| {
            if bare {
                repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
                repo.head_commit = Some(browsed.clone());
            }
            repo.file_browser.source = source.unwrap_or_default();
        });
        let ContextMenuAction::OpenFileHistory { subject, .. } =
            context_menu_action_for(&model, "Folder history")
        else {
            panic!("expected the folder's history");
        };
        let path = std::path::PathBuf::from("src");
        assert_eq!(
            subject,
            gitcomet_core::domain::HistorySubject::Folder { path, from }
        );
    }
}

#[gpui::test]
fn file_browser_folder_menu_copy_entries_carry_different_paths(cx: &mut gpui::TestAppContext) {
    let model = file_browser_folder_menu_model(cx, |_repo| {});

    let absolute = match context_menu_action_for(&model, "Copy absolute path") {
        ContextMenuAction::CopyText {
            subject: "Absolute path",
            text,
        } => text,
        _ => panic!("expected a CopyText action"),
    };
    let relative = match context_menu_action_for(&model, "Copy relative path") {
        ContextMenuAction::CopyText {
            subject: "Relative path",
            text,
        } => text,
        _ => panic!("expected a CopyText action"),
    };

    assert_eq!(relative, "src");
    assert!(
        absolute.ends_with("src") && absolute != relative,
        "the absolute entry has to be workdir-joined, got {absolute}"
    );
    #[cfg(target_os = "windows")]
    assert!(
        !absolute.contains('/'),
        "copy-path text should use Windows separators only: {absolute}"
    );
}

/// Without a configured editor the entry can only produce a "not configured"
/// error toast, so it must not be offered at all — the gate every other menu
/// carrying this entry applies.
#[gpui::test]
fn file_browser_folder_menu_hides_code_editor_entry_without_a_configured_editor(
    cx: &mut gpui::TestAppContext,
) {
    let _external_editor_guard = crate::external_editor::configured_setting_override_test_guard();
    crate::external_editor::set_configured_setting_override(None);

    let model = file_browser_folder_menu_model(cx, |_repo| {});

    assert!(!context_menu_has_entry(&model, "Open in code editor"));
    // The rest of the OS block does not depend on the editor setting.
    assert!(context_menu_has_entry(&model, "Open folder location"));
}

/// The search input is multiline and stores what was typed verbatim, so a lone
/// space is a non-empty query that filters nothing. Keying the disabled state
/// on `!is_empty()` would grey out working controls.
#[gpui::test]
fn file_browser_folder_menu_keeps_expand_live_for_a_whitespace_only_query(
    cx: &mut gpui::TestAppContext,
) {
    let model = file_browser_folder_menu_model(cx, |repo| {
        repo.file_browser.search_query = "   \n".to_string();
    });

    assert!(!context_menu_entry_disabled(&model, "Expand"));
    assert!(!context_menu_entry_disabled(
        &model,
        "Expand all under here"
    ));
}

/// `c` is matched on the key alone, so it has to mean one thing in every menu.
/// Before the split it selected the absolute path everywhere; it now selects
/// the relative one everywhere, and this pins the two menus together.
#[gpui::test]
fn copy_path_mnemonic_selects_the_relative_entry_in_every_menu(cx: &mut gpui::TestAppContext) {
    fn relative_entry_owns_the_mnemonic(model: &ContextMenuModel) {
        for item in &model.items {
            let ContextMenuItem::Entry {
                label, shortcut, ..
            } = item
            else {
                continue;
            };
            let mnemonic = shortcut
                .as_ref()
                .and_then(|s| s.as_ref().rsplit('+').next().map(str::to_ascii_lowercase));
            if label.as_ref() == "Copy relative path" {
                assert_eq!(
                    mnemonic.as_deref(),
                    Some("c"),
                    "the relative entry must own the copy mnemonic"
                );
            } else if label.as_ref() == "Copy absolute path" {
                assert_ne!(
                    mnemonic.as_deref(),
                    Some("c"),
                    "the absolute entry must not shadow it"
                );
            }
        }
    }

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let repo_id = RepoId(72);
    let commit_id = CommitId("aaaaaaaaaaaa".into());
    let path = std::path::PathBuf::from("src/lib.rs");
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_copy_mnemonic",
        std::process::id()
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.spec.workdir = workdir.clone();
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
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let status = host
                    .context_menu_model(
                        &PopoverKind::StatusFileMenu {
                            repo_id,
                            area: DiffArea::Unstaged,
                            path: path.clone(),
                        },
                        cx,
                    )
                    .expect("expected the status file menu");
                relative_entry_owns_the_mnemonic(&status);

                let commit = host
                    .context_menu_model(
                        &PopoverKind::ChangeFileMenu {
                            repo_id,
                            target: gitcomet_core::domain::DiffTarget::commit(
                                commit_id.clone(),
                                path.clone(),
                            ),
                            kind: gitcomet_core::domain::FileStatusKind::Modified,
                            is_submodule: false,
                        },
                        cx,
                    )
                    .expect("expected the commit file menu");
                relative_entry_owns_the_mnemonic(&commit);
            });
        });
    });
}

fn lfs_status_menu_labels(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repo_id: RepoId,
    path: &std::path::Path,
    configure: impl FnOnce(&mut RepoState, &mut AppState),
) -> Vec<(String, bool)> {
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_lfs_status_menu_{}",
        std::process::id(),
        repo_id.0
    ));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            set_test_file_status(
                &mut repo,
                path.to_path_buf(),
                gitcomet_core::domain::FileStatusKind::Modified,
                DiffArea::Unstaged,
            );
            let mut state = (*app_state_with_repo(repo.clone(), repo_id)).clone();
            let mut repo = state.repos.remove(0);
            configure(&mut repo, &mut state);
            state.repos.insert(0, repo);
            push_test_state(this, Arc::new(state), cx);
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
                            path: path.to_path_buf(),
                        },
                        cx,
                    )
                })
            })
            .expect("status file menu");
        assert!(
            !model
                .items
                .contains(&ContextMenuItem::Label("Git LFS".into())),
            "file actions should not have a separate Git LFS heading"
        );
        model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry {
                    label,
                    disabled_reason,
                    ..
                } => Some((label.to_string(), disabled_reason.is_some())),
                _ => None,
            })
            .collect()
    })
}

fn lfs_support(lockable: bool) -> gitcomet_core::large_files::LargeFileSupport {
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.lfs.filter_configured = true;
    support.lfs.has_lockable_patterns = lockable;
    support
        .lfs
        .tracked_patterns
        .push(gitcomet_core::large_files::LfsTrackedPattern {
            pattern: "*.psd".into(),
            source: std::path::PathBuf::from(".gitattributes"),
        });
    support
}

fn lfs_row(missing: bool, lockable: bool) -> gitcomet_core::large_files::UncommittedLargeFiles {
    let mut files = gitcomet_core::large_files::UncommittedLargeFiles::default();
    files.unstaged.insert(
        std::path::PathBuf::from("art/hero.psd"),
        gitcomet_core::large_files::LargeFileState {
            pointer: gitcomet_core::large_files::LargeFilePointer::Lfs(
                gitcomet_core::lfs::LfsPointer {
                    oid: gitcomet_core::lfs::LfsOid([4; 32]),
                    size: 10,
                },
            ),
            in_local_store: Some(!missing),
            worktree: Some(if missing {
                gitcomet_core::large_files::LargeFileWorktree::Pointer
            } else {
                gitcomet_core::large_files::LargeFileWorktree::Content
            }),
            lockable,
        },
    );
    files
}

/// Row entries follow the row: download for missing content, lock for
/// lockable files, track for plain files; nothing in a repo without LFS.
#[gpui::test]
fn status_file_menu_offers_git_lfs_entries_by_row_state(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let psd = std::path::Path::new("art/hero.psd");
    let has =
        |labels: &[(String, bool)], wanted: &str| labels.iter().any(|(label, _)| label == wanted);

    let plain_repo = lfs_status_menu_labels(cx, &view, RepoId(81), psd, |_, _| {});
    assert!(
        !plain_repo.iter().any(|(label, _)| label.contains("LFS")),
        "{plain_repo:?}"
    );

    let missing = lfs_status_menu_labels(cx, &view, RepoId(82), psd, |repo, _| {
        repo.large_file_support = Loadable::Ready(Arc::new(lfs_support(true)));
        repo.uncommitted_large_files = Arc::new(lfs_row(true, true));
    });
    assert!(has(&missing, "Download LFS content"), "{missing:?}");
    assert!(has(&missing, "Lock file"), "{missing:?}");

    let locked = lfs_status_menu_labels(cx, &view, RepoId(83), psd, |repo, _| {
        repo.large_file_support = Loadable::Ready(Arc::new(lfs_support(true)));
        repo.uncommitted_large_files = Arc::new(lfs_row(false, true));
        repo.lfs_locks = Loadable::Ready(Arc::new(vec![gitcomet_core::large_files::LfsLock {
            id: "1".into(),
            path: psd.to_path_buf(),
            owner: Some("alice".into()),
            locked_at: None,
        }]));
    });
    assert!(has(&locked, "Unlock (locked by alice)"), "{locked:?}");
    assert!(!has(&locked, "Download LFS content"));

    let untracked_type = lfs_status_menu_labels(
        cx,
        &view,
        RepoId(84),
        std::path::Path::new("scene.blend"),
        |repo, state| {
            repo.large_file_support = Loadable::Ready(Arc::new(lfs_support(false)));
            state.large_file_tools.git_lfs =
                gitcomet_core::large_file_tools::ToolAvailability::NotFound {
                    detail: "Git cannot run `git lfs`.".into(),
                };
        },
    );
    assert!(
        untracked_type.iter().any(|(label, disabled)| label
            == "Track *.blend in Git LFS (install git-lfs)"
            && *disabled),
        "missing tool lists the entry disabled: {untracked_type:?}"
    );
}

fn annex_support(initialized: bool) -> gitcomet_core::large_files::LargeFileSupport {
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.has_annex_dir = true;
    support.annex.uuid = initialized.then(|| "u-here".to_string());
    support.annex.repositories = vec![
        gitcomet_core::large_files::AnnexRepository {
            uuid: "u-here".into(),
            description: "laptop".into(),
            remote_name: None,
            special_type: None,
            special_name: None,
            trust: gitcomet_core::large_files::AnnexTrust::Semitrusted,
            here: true,
        },
        gitcomet_core::large_files::AnnexRepository {
            uuid: "u-backup".into(),
            description: String::new(),
            remote_name: Some("backup".into()),
            special_type: Some("directory".into()),
            special_name: None,
            trust: gitcomet_core::large_files::AnnexTrust::Semitrusted,
            here: false,
        },
        gitcomet_core::large_files::AnnexRepository {
            uuid: "u-nas".into(),
            // Another clone's special remote, not enabled here.
            description: "nas".into(),
            remote_name: None,
            special_type: Some("rsync".into()),
            special_name: Some("nas".into()),
            trust: gitcomet_core::large_files::AnnexTrust::Semitrusted,
            here: false,
        },
    ];
    support
}

#[gpui::test]
fn review_annex_sync_menu_disables_only_for_a_running_pull_or_push(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(991);
    for (pull, worktree_pull, push, disabled) in
        [(1, 0, 0, false), (1, 1, 0, true), (0, 0, 1, true)]
    {
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, &std::env::temp_dir());
                repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
                repo.pull_in_flight = pull;
                repo.worktree_pull_in_flight = worktree_pull;
                repo.push_in_flight = push;
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    let model = host
                        .context_menu_model(
                            &PopoverKind::annex(repo_id, AnnexPopoverKind::SectionMenu),
                            cx,
                        )
                        .unwrap();
                    assert_eq!(
                        context_menu_entry_disabled(&model, "Sync with remotes"),
                        disabled
                    );
                });
            });
        });
    }
}

#[gpui::test]
fn review_adjusted_branch_menus_disable_merge_and_squash(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(992);
    let commit_id = CommitId("deadbeefdeadbeef".into());
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            let mut repo = commit_menu_test_repo(repo_id, &commit_id);
            repo.head_branch = Loadable::Ready("adjusted/main(unlocked)".into());
            repo.remote_branches =
                Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
                    remote: "origin".into(),
                    name: "feature".into(),
                    target: commit_id.clone(),
                }]));
            repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                for target in [
                    BranchMenuTarget::local("feature".to_string()),
                    BranchMenuTarget::remote("origin".to_string(), "feature".to_string()),
                ] {
                    let model = host
                        .context_menu_model(&PopoverKind::BranchMenu { repo_id, target }, cx)
                        .unwrap();
                    assert!(context_menu_entry_disabled(
                        model.submenu("Merge"),
                        "Merge into current"
                    ));
                    assert!(context_menu_entry_disabled(
                        model.submenu("Merge"),
                        "Squash into current"
                    ));
                }
                let model = host
                    .context_menu_model(
                        &PopoverKind::CommitMenu {
                            repo_id,
                            commit_id: commit_id.clone(),
                            refs: CommitMenuRefs::All,
                        },
                        cx,
                    )
                    .unwrap();
                assert!(context_menu_entry_disabled(
                    model.submenu("Merge"),
                    "Merge deadbeef into adjusted/main(unlocked)"
                ));
            });
        });
    });
}

#[gpui::test]
fn review_annex_repository_menu_shows_description_with_local_remote_name(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(993);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &std::env::temp_dir());
            let mut support = annex_support(true);
            support.annex.repositories[1].description = "Archive".into();
            repo.large_file_support = Loadable::Ready(Arc::new(support));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let model = host.context_menu_model(&PopoverKind::annex(repo_id, AnnexPopoverKind::RepositoryMenu { uuid: "u-backup".into() }), cx).unwrap();
                assert!(matches!(&model.items[0], ContextMenuItem::Header(label) if label.as_ref() == "Archive [backup]"));
            });
        });
    });
}

#[gpui::test]
fn hunk_and_line_menus_honor_the_current_pane_permissions(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let id = RepoId(996);
    let target = DiffTarget::working_tree("file.rs".into(), DiffArea::Unstaged);
    let patch =
        "diff --git a/file.rs b/file.rs\n--- a/file.rs\n+++ b/file.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|_, app| {
        let mut repo = opening_repo_state(id, &std::env::temp_dir());
        repo.diff_state.diff_target = Some(target.clone());
        repo.diff_state.diff = Loadable::Ready(Arc::new(
            gitcomet_core::domain::Diff::from_unified(target, patch),
        ));
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, id), cx)
        });
    });
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        let hunk = PopoverKind::DiffHunkMenu {
            repo_id: id,
            src_ix: 3,
        };
        let editor = PopoverKind::DiffEditorMenu {
            context_actions: Vec::new(),
            repo_id: Some(id),
            area: DiffArea::Unstaged,
            path: Some("file.rs".into()),
            hunk_patch: Some(patch.into()),
            hunks_count: 1,
            lines_patch: Some(patch.into()),
            discard_lines_patch: Some(patch.into()),
            lines_count: 1,
            copy_text: Some("new".to_owned()),
            copy_target: None,
        };
        for (stage, edit) in [(true, true), (true, false), (false, false)] {
            let mut policy = gitcomet_extension_api::DiffPanePolicy::default();
            policy.allow_stage = stage;
            policy.allow_edit = edit;
            renderer.update(app, |pane, _| pane.store.set_policy(policy));
            host.update(app, |host, cx| {
                let structural = PopoverKind::DiffStructuralMenu { items: Vec::new() };
                for kind in [&hunk, &editor, &structural] {
                    let model = host.context_menu_model(kind, cx).unwrap();
                    assert_eq!(model.items.iter().any(|item| matches!(
                        item, ContextMenuItem::Entry { label, shortcut: Some(key), .. }
                            if label.as_ref() == "Edit file" && key.as_ref() == components::alt_shortcut("E")
                    )), edit);
                    if matches!(kind, PopoverKind::DiffStructuralMenu { .. }) { continue; }
                    assert_eq!(context_menu_entry_disabled(&model, "Stage hunk"), !stage);
                    assert_eq!(context_menu_entry_disabled(&model, "Discard hunk"), !edit);
                    if matches!(kind, PopoverKind::DiffEditorMenu { .. }) {
                        assert_eq!(context_menu_entry_disabled(&model, "Stage line"), !stage);
                        assert_eq!(context_menu_entry_disabled(&model, "Discard line"), !edit);
                        assert!(!context_menu_entry_disabled(&model, "Copy"));
                    }
                }
            });
        }
        let mut policy = gitcomet_extension_api::DiffPanePolicy::default();
        policy.allow_stage = false;
        renderer.update(app, |pane, _| pane.store.set_policy(policy));
        host.update(app, |host, cx| {
            let mut menu = editor.clone();
            let PopoverKind::DiffEditorMenu { hunk_patch, lines_patch, discard_lines_patch, .. } = &mut menu else {
                unreachable!()
            };
            *hunk_patch = None;
            *lines_patch = None;
            *discard_lines_patch = None;
            let model = host.context_menu_model(&menu, cx).unwrap();
            assert_disabled_reason(&model, "Stage line", "The staging area is read-only in this view.");
            assert_disabled_reason(
                &model, "Discard line",
                "This editor requires staging access to prepare line or hunk changes.",
            );

            let hunk_without_patch = PopoverKind::DiffHunkMenu {repo_id: id, src_ix: 0};
            let model = host.context_menu_model(&hunk_without_patch, cx).unwrap();
            assert_disabled_reason(
                &model, "Discard hunk", "Select changes that can be applied as a patch."
            );
        });
        renderer.update(app, |pane, _| {
            pane.store.set_policy(gitcomet_extension_api::DiffPanePolicy::default());
            pane.store.set_linked(true);
        });
        let mut staged = editor.clone();
        let PopoverKind::DiffEditorMenu { area, .. } = &mut staged else {
            unreachable!();
        };
        *area = DiffArea::Staged;
        host.update(app, |host, cx| {
            for (kind, labels) in [
                (&hunk, &["Stage hunk", "Discard hunk"][..]),
                (&editor, &["Stage line", "Discard line", "Stage hunk", "Discard hunk"][..]),
                (&staged, &["Unstage line", "Unstage hunk"][..]),
            ] {
                let model = host.context_menu_model(kind, cx).unwrap();
                for &label in labels {
                    assert_disabled_reason(
                        &model, label,
                        "This preview is read-only. Open the linked worktree in its own tab to make changes.",
                    );
                }
                if matches!(kind, PopoverKind::DiffEditorMenu { .. }) {
                    assert!(!context_menu_entry_disabled(&model, "Copy"));
                }
            }
        });
    });
}

#[gpui::test]
fn review_hunk_menu_uses_rendered_large_file_target(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::large_files::{LargeFileContent, LargeFilePointer, LargeFileSide};
    use gitcomet_state::model::{ForeignDiffOrigin, InlineSubmoduleDiffState};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(994);
    let renderer = diff_renderer(cx, &view);
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &std::env::temp_dir());
            let target = DiffTarget::working_tree("asset.txt".into(), DiffArea::Unstaged);
            let diff = Arc::new(gitcomet_core::domain::Diff::from_unified(target.clone(), "diff --git a/asset.txt b/asset.txt\n--- a/asset.txt\n+++ b/asset.txt\n@@ -1 +1 @@\n-before\n+after\n"));
            repo.diff_state.diff_target = Some(target.clone());
            repo.diff_state.diff = Loadable::Ready(diff.clone());
            repo.diff_state.diff_file = Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffText::new("asset.txt".into(), Some("before\n".into()), Some("after\n".into())))));
            let large = LargeFileSide {
                pointer: LargeFilePointer::Lfs(gitcomet_core::lfs::LfsPointer { oid: gitcomet_core::lfs::LfsOid([9; 32]), size: 12 }),
                content: LargeFileContent::Available,
            };
            repo.diff_state.inline_submodule_diff = Some(InlineSubmoduleDiffState {
                origin: ForeignDiffOrigin::Submodule, submodule_repo_path: "/tmp/sub".into(), parent_submodule_path: "sub".into(),
                entries: Arc::from([]), selected_ix: 0, target, rev: 1, diff_rev: 1,
                diff: Loadable::Ready(diff), diff_file_rev: 1,
                diff_file: Loadable::Ready(Some(Arc::new(gitcomet_core::domain::FileDiffText::new("asset.txt".into(), Some("before\n".into()), Some("after\n".into())).with_large_sides(Some(large.clone()), Some(large))))),
                diff_file_image: Loadable::NotLoaded,
            });
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            assert!(renderer.read(cx).displays_converted_payload());
            this.popover_host.update(cx, |host, cx| {
                let model = host
                    .context_menu_model(&PopoverKind::DiffHunkMenu { repo_id, src_ix: 3 }, cx)
                    .unwrap();
                assert_disabled_reason(
                    &model,
                    "Stage hunk",
                    "Line and hunk actions require the original, unconverted file content.",
                );
            });
        });
    });
}

/// Only the load compares converted bytes with the stored ones, so a path
/// with a textconv is undecided until its text arrives.
#[gpui::test]
fn textconv_path_offers_hunk_actions_and_blame_only_for_stored_lines(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{FileDiffText, FileDiffTextSource, SideLease};
    use gitcomet_core::text_format::{TextAttributes, TextConversion};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let view_store = store.clone();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(view_store, events, None, window, cx));
    let repo_id = RepoId(995);
    let target = DiffTarget::working_tree("notes.md".into(), DiffArea::Unstaged);
    let converted_side = |text: &str| {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), text).unwrap();
        FileDiffTextSource::new(file.path().to_owned()).with_lease(SideLease::file(file))
    };
    let renderer = diff_renderer(cx, &view);
    let mut show = |diff_file: Loadable<Option<Arc<FileDiffText>>>| {
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, &std::env::temp_dir());
                repo.diff_state.diff_target = Some(target.clone());
                repo.diff_state.diff = Loadable::Ready(Arc::new(gitcomet_core::domain::Diff::from_unified(target.clone(), "diff --git a/notes.md b/notes.md\n--- a/notes.md\n+++ b/notes.md\n@@ -1 +1 @@\n-before\n+after\n")));
                repo.diff_state.diff_file = diff_file;
                repo.diff_state.text_attributes = Loadable::Ready(Arc::new(TextAttributes {
                    textconv: Some(TextConversion {
                        driver: "crypt".into(),
                        command: "crypt diff".into(),
                        fingerprint: 1,
                    }),
                    ..TextAttributes::default()
                }));
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
                renderer.update(cx, |renderer, cx| {
                    renderer.set_annotate_enabled(false, cx);
                    renderer.set_annotate_enabled(true, cx);
                });
            });
        });
        store.barrier_for_test().recv().unwrap();
        let blame_requested = !matches!(
            store.snapshot().repos[0].diff_state.blame,
            Loadable::NotLoaded
        );
        let stage_hunk_offered = cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(&PopoverKind::DiffHunkMenu { repo_id, src_ix: 3 }, cx)
                        .is_some_and(|model| !context_menu_entry_disabled(&model, "Stage hunk"))
                })
            })
        });
        let blame_painted = cx.update(|_, app| renderer.read(app).annotation_active());
        (stage_hunk_offered, blame_requested, blame_painted)
    };

    assert_eq!(show(Loadable::Loading), (false, false, false), "undecided");
    let converted = FileDiffText::new_sources(
        "notes.md".into(),
        Some(converted_side("before\n")),
        Some(converted_side("after\n")),
    );
    assert_eq!(
        show(Loadable::Ready(Some(Arc::new(converted)))),
        (false, false, false),
        "converted text"
    );
    let stored = FileDiffText::new(
        "notes.md".into(),
        Some("before\n".into()),
        Some("after\n".into()),
    );
    assert_eq!(
        show(Loadable::Ready(Some(Arc::new(stored)))),
        (true, true, true),
        "the lines Git stores"
    );
}

fn annex_row(present: Option<bool>) -> gitcomet_core::large_files::UncommittedLargeFiles {
    let mut files = gitcomet_core::large_files::UncommittedLargeFiles::default();
    files.unstaged.insert(
        std::path::PathBuf::from("art/hero.psd"),
        gitcomet_core::large_files::LargeFileState {
            pointer: gitcomet_core::large_files::LargeFilePointer::Annex(
                gitcomet_core::annex::parse_key("SHA256E-s10--abc.psd").unwrap(),
            ),
            in_local_store: present,
            worktree: None,
            lockable: false,
        },
    );
    files
}

#[gpui::test]
fn status_file_menu_offers_git_annex_entries_by_presence(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let psd = std::path::Path::new("art/hero.psd");
    let has = |labels: &[(String, bool)], wanted: &str| labels.iter().any(|(l, _)| l == wanted);

    let absent = lfs_status_menu_labels(cx, &view, RepoId(91), psd, |repo, _| {
        repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
        repo.uncommitted_large_files = Arc::new(annex_row(Some(false)));
    });
    assert!(has(&absent, "Get content"), "{absent:?}");
    assert!(!has(&absent, "Drop local content"), "{absent:?}");
    assert!(has(&absent, "Copy to backup") && has(&absent, "Move to backup"));
    assert!(
        !has(&absent, "Copy to nas"),
        "unreachable remotes are not targets"
    );

    let present = lfs_status_menu_labels(cx, &view, RepoId(92), psd, |repo, _| {
        repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
        repo.uncommitted_large_files = Arc::new(annex_row(Some(true)));
    });
    assert!(has(&present, "Drop local content") && !has(&present, "Get content"));
    assert!(has(&present, "Drop even without other copies"));

    let missing_tool = lfs_status_menu_labels(cx, &view, RepoId(93), psd, |repo, state| {
        repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
        repo.uncommitted_large_files = Arc::new(annex_row(None));
        state.large_file_tools.git_annex =
            gitcomet_core::large_file_tools::ToolAvailability::NotFound {
                detail: "Git cannot run `git annex`.".into(),
            };
    });
    assert!(
        missing_tool
            .iter()
            .any(|(label, disabled)| label == "Get content (install git-annex)" && *disabled),
        "{missing_tool:?}"
    );
}

fn annex_menu_labels(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repo_id: RepoId,
    support: gitcomet_core::large_files::LargeFileSupport,
    kind: AnnexPopoverKind,
) -> Vec<String> {
    annex_menu_labels_on(cx, view, repo_id, support, kind, "main")
}

fn annex_menu_labels_on(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
    repo_id: RepoId,
    support: gitcomet_core::large_files::LargeFileSupport,
    kind: AnnexPopoverKind,
    head: &str,
) -> Vec<String> {
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_annex_menu_{}",
        std::process::id(),
        repo_id.0
    ));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, &workdir);
            repo.large_file_support = Loadable::Ready(Arc::new(support));
            repo.head_branch = Loadable::Ready(head.to_string());
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|_window, app| {
        let model = view
            .update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_model(&PopoverKind::annex(repo_id, kind), cx)
                })
            })
            .expect("annex menu");
        model
            .entry_labels()
            .into_iter()
            .map(str::to_string)
            .collect()
    })
}

#[gpui::test]
fn annex_section_and_repository_menus_follow_repo_state(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let fresh = annex_menu_labels(
        cx,
        &view,
        RepoId(101),
        annex_support(false),
        AnnexPopoverKind::SectionMenu,
    );
    assert_eq!(
        fresh,
        ["Initialize git-annex in this clone", "Hide git-annex"]
    );

    let section = annex_menu_labels(
        cx,
        &view,
        RepoId(102),
        annex_support(true),
        AnnexPopoverKind::SectionMenu,
    );
    for wanted in [
        "Sync with remotes",
        "Adjusted branch: unlock all files",
        "Add special remote",
        "Set number of copies",
    ] {
        assert!(
            section.iter().any(|l| l == wanted),
            "{wanted} in {section:?}"
        );
    }
    for wanted in ["Find unused content", "Open git-annex webapp"] {
        assert!(
            section.iter().any(|l| l == wanted),
            "{wanted} in {section:?}"
        );
    }
    assert!(
        !section.iter().any(|l| l == "Stop git-annex assistant"),
        "no assistant runs: {section:?}"
    );
    let mut running = annex_support(true);
    running.annex.assistant_running = true;
    let running = annex_menu_labels(
        cx,
        &view,
        RepoId(106),
        running,
        AnnexPopoverKind::SectionMenu,
    );
    assert!(running.iter().any(|l| l == "Stop git-annex assistant"));
    let adjusted = annex_menu_labels_on(
        cx,
        &view,
        RepoId(103),
        annex_support(true),
        AnnexPopoverKind::SectionMenu,
        "adjusted/main(unlocked)",
    );
    assert!(
        adjusted
            .iter()
            .any(|l| l == "Leave adjusted branch (back to main)")
    );

    let backup = annex_menu_labels(
        cx,
        &view,
        RepoId(104),
        annex_support(true),
        AnnexPopoverKind::RepositoryMenu {
            uuid: "u-backup".into(),
        },
    );
    assert!(
        backup.iter().any(|l| l == "Copy all content to backup"),
        "{backup:?}"
    );
    assert!(backup.iter().any(|l| l == "Mark as untrusted"));
    assert!(
        !backup.iter().any(|l| l == "Mark as semitrusted"),
        "current level is omitted"
    );

    let nas = annex_menu_labels(
        cx,
        &view,
        RepoId(105),
        annex_support(true),
        AnnexPopoverKind::RepositoryMenu {
            uuid: "u-nas".into(),
        },
    );
    assert!(
        nas.iter().any(|l| l == "Enable nas in this clone"),
        "{nas:?}"
    );
}

#[gpui::test]
fn annex_text_prompts_submit_on_enter(cx: &mut gpui::TestAppContext) {
    for (prompt, text) in [
        (
            AnnexPrompt::AddSpecialRemote,
            "backup directory directory=/tmp/backup encryption=none",
        ),
        (
            AnnexPrompt::EnableSpecialRemote {
                name: "backup".into(),
            },
            "backup directory=/tmp/backup",
        ),
        (
            AnnexPrompt::Describe {
                repository: "here".into(),
                current: String::new(),
            },
            "laptop",
        ),
        (AnnexPrompt::Numcopies { current: Some(1) }, "2"),
    ] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            view.update(app, |view, cx| {
                view.open_popover_at(
                    PopoverKind::annex(RepoId(1), AnnexPopoverKind::Prompt(prompt)),
                    point(px(72.0), px(72.0)),
                    window,
                    cx,
                );
                view.popover_host.update(cx, |host, cx| {
                    host.submodule_ref_input
                        .update(cx, |input, cx| input.set_text(text, cx));
                });
            });
        });
        cx.run_until_parked();
        crate::test_support::refresh_and_draw(cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, app| {
            assert!(
                !view.read(app).popover_host.read(app).is_open(),
                "Enter should submit {text}"
            )
        });
    }
}

#[gpui::test]
fn annex_unused_prompt_drops_only_a_loaded_listing(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_annex_unused",
        std::process::id()
    ));
    let push = |cx: &mut gpui::VisualTestContext,
                unused: Loadable<Arc<gitcomet_core::large_files::AnnexUnused>>| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, &workdir);
                repo.large_file_support = Loadable::Ready(Arc::new(annex_support(true)));
                repo.annex_unused = unused;
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
    };
    let prompt = PopoverKind::annex(repo_id, AnnexPopoverKind::Prompt(AnnexPrompt::Unused));
    let open_and_submit = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.open_popover_at(
                        prompt.clone(),
                        gpui::point(gpui::px(0.0), gpui::px(0.0)),
                        window,
                        cx,
                    );
                    host.submit_annex_prompt(window, cx);
                });
            });
        });
        cx.update(|_window, app| test_support::popover_kind(view.read(app), app))
    };

    push(cx, Loadable::Loading);
    assert_eq!(
        open_and_submit(cx),
        Some(prompt.clone()),
        "Enter must not drop while the listing loads"
    );
    push(
        cx,
        Loadable::Ready(Arc::new(gitcomet_core::large_files::AnnexUnused::default())),
    );
    assert_eq!(open_and_submit(cx), Some(prompt.clone()), "nothing to drop");

    push(
        cx,
        Loadable::Ready(Arc::new(gitcomet_core::large_files::AnnexUnused {
            entries: vec![gitcomet_core::large_files::AnnexUnusedEntry {
                number: 1,
                key: "SHA256E-s4--old.bin".into(),
                kind: gitcomet_core::large_files::AnnexUnusedKind::Unused,
            }],
        })),
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    prompt.clone(),
                    gpui::point(gpui::px(0.0), gpui::px(0.0)),
                    window,
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("annex_prompt_force_unused").is_some(),
        "a listing offers the forced drop too"
    );
    assert_eq!(open_and_submit(cx), None, "a listed item drops and closes");
}

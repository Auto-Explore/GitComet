use super::*;

fn open_popover_and_draw(
    view: &gpui::Entity<GitCometView>,
    kind: PopoverKind,
    cx: &mut gpui::VisualTestContext,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    kind,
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
}

fn assert_popover_open(view: &gpui::Entity<GitCometView>, app: &gpui::App, expected: bool) {
    let is_open = view.read(app).popover_host.read(app).is_open();
    assert_eq!(is_open, expected);
}

// ── Category 1: Esc hint renders on Cancel buttons ──

#[gpui::test]
fn force_push_confirm_renders_cancel_hint(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::ForcePushConfirm { repo_id: RepoId(1) },
        cx,
    );
    cx.debug_bounds("force_push_cancel_hint")
        .expect("expected force push Cancel shortcut hint");
}

#[gpui::test]
fn stash_prompt_renders_cancel_hint(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) =
        super::branch::create_tracking_store("stash_prompt_renders_cancel_hint");
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(&view, PopoverKind::StashPrompt(StashSeed::All), cx);
    cx.debug_bounds("stash_cancel_hint")
        .expect("expected stash Cancel shortcut hint");
}

#[gpui::test]
fn reset_prompt_renders_cancel_hint(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::ResetPrompt {
            repo_id: RepoId(1),
            target: "HEAD".to_string(),
            mode: ResetMode::Mixed,
        },
        cx,
    );
    cx.debug_bounds("reset_cancel_hint")
        .expect("expected reset Cancel shortcut hint");
}

#[gpui::test]
fn force_push_confirm_overwrites_only_the_remote_tip_it_showed(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{Branch, CommitId, RemoteBranch, RepoSpec, Upstream};
    use gitcomet_state::model::{AppState, Loadable, RepoState};

    let repo_id = RepoId(1);
    let temp = tempfile::tempdir().expect("test workdir");
    let workdir = temp.path().to_path_buf();
    let tracking = Arc::new(super::branch::TrackingRepo::new(workdir.clone()));
    let oid = |digit: char| CommitId(Arc::from(digit.to_string().repeat(40)));
    let state = |remote_tip: CommitId| {
        let mut repo = RepoState::new_opening(
            repo_id,
            RepoSpec {
                workdir: workdir.clone(),
            },
        );
        repo.open = Loadable::Ready(());
        repo.head_branch = Loadable::Ready("main".to_string());
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: "main".to_string(),
            target: oid('1'),
            upstream: Some(Upstream {
                remote: "origin".to_string(),
                branch: "main".to_string(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
            remote: "origin".to_string(),
            name: "main".to_string(),
            target: remote_tip,
        }]));
        Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            ..AppState::test_default()
        })
    };
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let show = |cx: &mut gpui::VisualTestContext, state: Arc<AppState>| {
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.store.replace_snapshot_for_test(Arc::clone(&state));
                crate::view::test_support::push_test_state(this, state, cx);
            });
            let _ = window.draw(app);
        });
    };
    show(cx, state(oid('2')));
    cx.update(|_window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        view.read(app)
            .store
            .insert_repo_for_test(repo_id, tracking.clone());
    });
    open_popover_and_draw(&view, PopoverKind::ForcePushConfirm { repo_id }, cx);
    // An automatic fetch moves origin/main while the dialog is open.
    show(cx, state(oid('3')));
    let center = cx
        .debug_bounds("force_push_go")
        .expect("expected the force push button")
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
    super::branch::wait_until("the force push to run", || !tracking.actions().is_empty());
    assert_eq!(
        tracking.actions(),
        [format!("force-push:origin/main:{}", oid('2'))],
        "the push must not overwrite a remote commit the dialog never showed"
    );
}

#[gpui::test]
fn merge_commit_confirm_runs_the_merge_mode_it_was_opened_for(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::{CommitId, RepoSpec};
    use gitcomet_state::model::{AppState, Loadable, RepoState};

    for (fast_forward, flag) in [
        (MergeFastForward::Allow, "--ff"),
        (MergeFastForward::Never, "--no-ff"),
    ] {
        let repo_id = RepoId(1);
        let temp = tempfile::tempdir().expect("test workdir");
        let workdir = temp.path().to_path_buf();
        let tracking = Arc::new(super::branch::TrackingRepo::new(workdir.clone()));
        let commit_id = CommitId(Arc::from("4".repeat(40)));
        let mut repo = RepoState::new_opening(repo_id, RepoSpec { workdir });
        repo.open = Loadable::Ready(());
        repo.head_branch = Loadable::Ready("main".to_string());
        let state = Arc::new(AppState {
            repos: vec![repo],
            active_repo: Some(repo_id),
            ..AppState::test_default()
        });
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            view.update(app, |this, cx| {
                this.store.replace_snapshot_for_test(Arc::clone(&state));
                crate::view::test_support::push_test_state(this, state, cx);
            });
            view.read(app)
                .store
                .insert_repo_for_test(repo_id, tracking.clone());
            let _ = window.draw(app);
        });
        open_popover_and_draw(
            &view,
            PopoverKind::MergeCommitConfirm {
                repo_id,
                commit_id: commit_id.clone(),
                fast_forward,
            },
            cx,
        );
        let center = cx
            .debug_bounds("merge_commit_confirm")
            .expect("expected the Merge button")
            .center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        super::branch::wait_until("the merge to run", || !tracking.actions().is_empty());
        assert_eq!(
            tracking.actions(),
            [format!("merge:{}:{flag}", commit_id.as_ref())]
        );
    }
}

#[gpui::test]
fn special_remote_banner_confirms_or_removes_a_remote_someone_else_configured(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_core::large_files::{AnnexRemoteCheck, LargeFileSupport};
    use gitcomet_state::model::{AppState, Loadable, RepoState};

    let repo_id = RepoId(1);
    let temp = tempfile::tempdir().expect("test workdir");
    let tracking = Arc::new(super::branch::TrackingRepo::new(temp.path().to_path_buf()));
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: temp.path().to_path_buf(),
        },
    );
    repo.open = Loadable::Ready(());
    let mut support = LargeFileSupport::default();
    support.annex.unverified_remotes = vec![AnnexRemoteCheck {
        name: "backup".into(),
        configuration: "type=rsync rsyncurl=elsewhere.example:/files".into(),
        id: "7".into(),
    }];
    repo.large_file_support = Loadable::Ready(Arc::new(support));
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            this.store.replace_snapshot_for_test(Arc::clone(&state));
            crate::view::test_support::push_test_state(this, state, cx);
        });
        view.read(app)
            .store
            .insert_repo_for_test(repo_id, tracking.clone());
        let _ = window.draw(app);
    });
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let center = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector}"))
            .center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };
    assert!(cx.debug_bounds("annex_remote_check_details").is_some());
    click(cx, "annex_remote_check_not_mine");
    assert!(cx.debug_bounds("annex_remote_check_confirm").is_none());
    click(cx, "annex_remote_check_back");
    click(cx, "annex_remote_check_confirm");
    click(cx, "annex_remote_check_not_mine");
    click(cx, "annex_remote_check_remove");
    super::branch::wait_until("both commands to run", || tracking.actions().len() == 2);
    assert_eq!(
        tracking.actions(),
        ["annex-verifyremote:backup:7", "remove-remote:backup"]
    );
    assert!(
        cx.debug_bounds("annex_remote_check_remove").is_none(),
        "the banner returns to its first question"
    );
    click(cx, "annex_remote_check_later");
    assert!(
        cx.debug_bounds("annex_remote_check_details").is_none(),
        "Later hides it for this session"
    );
}

// ── Category 2: Esc dismisses popovers ──

#[gpui::test]
fn force_push_confirm_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::ForcePushConfirm { repo_id: RepoId(1) },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn stash_prompt_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events, _repo, _workdir) =
        super::branch::create_tracking_store("stash_prompt_escape_closes");
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(&view, PopoverKind::StashPrompt(StashSeed::All), cx);
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn reset_prompt_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::ResetPrompt {
            repo_id: RepoId(1),
            target: "HEAD".to_string(),
            mode: ResetMode::Mixed,
        },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn pull_reconcile_prompt_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::PullReconcilePrompt { repo_id: RepoId(1) },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn terminal_shutdown_confirm_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::TerminalShutdownConfirm(TerminalShutdownPrompt {
            action: TerminalShutdownAction::CloseWindow,
            summary: TerminalShutdownSummary::default(),
        }),
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn discard_changes_confirm_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::DiscardChangesConfirm {
            repo_id: RepoId(1),
            area: DiffArea::Unstaged,
            path: None,
        },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn submodule_change_pointer_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::Repo {
            repo_id: RepoId(1),
            kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::ChangePointerPrompt {
                path: std::path::PathBuf::from("."),
            }),
        },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

/// Seed `repo_id` with `path` untracked in the unstaged lane.
///
/// The dialog prefills itself from `add_to_gitignore_target`, which refuses any
/// path it cannot confirm is untracked — so without this the field opens empty.
fn seed_untracked(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    path: &str,
) {
    let path = std::path::PathBuf::from(path);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                repo_id,
                gitcomet_core::domain::RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_gitignore_dialog"),
                },
            );
            repo.status = Loadable::Ready(
                gitcomet_core::domain::RepoStatus {
                    staged: std::sync::Arc::new(vec![]),
                    unstaged: std::sync::Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path,
                        kind: gitcomet_core::domain::FileStatusKind::Untracked,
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
            this.popover_host.update(cx, |host, _cx| {
                host.state = Arc::clone(&state);
            });
            cx.notify();
        });
    });
}

/// Read the current text of the "Add to .gitignore" pattern field.
fn gitignore_pattern_text(view: &gpui::Entity<GitCometView>, app: &gpui::App) -> String {
    view.read(app)
        .popover_host
        .read(app)
        .gitignore_patterns_input
        .read(app)
        .text()
        .to_string()
}

#[gpui::test]
fn add_to_gitignore_prompt_escape_closes(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    open_popover_and_draw(
        &view,
        PopoverKind::AddToGitignorePrompt {
            repo_id: RepoId(1),
            area: DiffArea::Unstaged,
            path: std::path::PathBuf::from("build/out.log"),
        },
        cx,
    );
    cx.update(|_window, app| assert_popover_open(&view, app, true));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

#[gpui::test]
fn add_to_gitignore_prompt_prefills_the_anchored_file_pattern(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    seed_untracked(&view, cx, RepoId(1), "build/out.log");
    open_popover_and_draw(
        &view,
        PopoverKind::AddToGitignorePrompt {
            repo_id: RepoId(1),
            area: DiffArea::Unstaged,
            path: std::path::PathBuf::from("build/out.log"),
        },
        cx,
    );

    cx.update(|_window, app| {
        assert_eq!(
            gitignore_pattern_text(&view, app),
            "/build/out.log",
            "the field opens on the File scope, anchored at the repository root"
        );
    });
}

#[gpui::test]
fn add_to_gitignore_prompt_scope_switch_rewrites_the_pattern(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    seed_untracked(&view, cx, RepoId(1), "build/out.log");
    open_popover_and_draw(
        &view,
        PopoverKind::AddToGitignorePrompt {
            repo_id: RepoId(1),
            area: DiffArea::Unstaged,
            path: std::path::PathBuf::from("build/out.log"),
        },
        cx,
    );

    for (scope, expected) in [
        (gitcomet_core::gitignore::GitignoreScope::Folder, "/build/"),
        (gitcomet_core::gitignore::GitignoreScope::Extension, "*.log"),
        (
            gitcomet_core::gitignore::GitignoreScope::File,
            "/build/out.log",
        ),
    ] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.set_add_to_gitignore_scope(scope, cx);
                });
            });
        });
        cx.update(|_window, app| {
            assert_eq!(gitignore_pattern_text(&view, app), expected);
        });
    }
}

#[gpui::test]
fn add_to_gitignore_prompt_submits_the_hand_edited_pattern(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });

    let path = std::path::PathBuf::from("build/out.log");
    open_popover_and_draw(
        &view,
        PopoverKind::AddToGitignorePrompt {
            repo_id: RepoId(1),
            area: DiffArea::Unstaged,
            path: path.clone(),
        },
        cx,
    );

    // The user trims the suggestion down to the whole directory, and leaves a
    // blank line behind while doing it.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.gitignore_patterns_input.update(cx, |input, cx| {
                    input.set_text("/target/\n\n  *.tmp  ", cx);
                });
            });
        });
    });

    cx.update(|_window, app| {
        let patterns = view
            .read(app)
            .popover_host
            .read(app)
            .add_to_gitignore_patterns(app);
        assert_eq!(
            patterns,
            vec!["/target/".to_string(), "*.tmp".to_string()],
            "blank lines are dropped and each line is trimmed, so a stray edit \
             cannot write an empty or space-padded pattern"
        );
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.submit_add_to_gitignore(RepoId(1), DiffArea::Unstaged, path.clone(), cx);
            });
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
        assert_popover_open(&view, app, false);
    });
}

/// Prompts share one rule, one detail line and one action row. Hand-rolling any
/// of them is how the detail line ended up at two different sizes.
#[test]
fn prompts_use_the_shared_shell_pieces() {
    let mut offenders = Vec::new();
    let dir = std::path::Path::new("src/view/panels/popover");
    for entry in std::fs::read_dir(dir).expect("read popover dir") {
        let path = entry.expect("dir entry").path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if !name.ends_with(".rs") || name == "mod.rs" {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("read source");
        let compact: String = source.split_whitespace().collect::<Vec<_>>().join(" ");
        for (pattern, helper) in [
            (
                "div() .border_t_1() .border_color(theme.colors.stroke.default)",
                "popover_rule",
            ),
            (
                "div() .px_2() .py_1() .flex() .items_center() .justify_between()",
                "prompt_footer_row",
            ),
            (
                ".px_2() .py_1() .text_size(theme.ui_text(14.0)) .text_color(theme.colors.foreground.secondary)",
                "popover_detail",
            ),
        ] {
            if compact.contains(pattern) {
                offenders.push(format!("{name}: use `{helper}`"));
            }
        }
    }

    assert!(offenders.is_empty(), "{offenders:#?}");
}

#[gpui::test]
fn long_truncated_values_never_widen_their_dialog(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    let branch_exists = |target: &str| PopoverKind::BranchExistsPrompt {
        repo_id: RepoId(1),
        name: "main".to_string(),
        target: target.to_string(),
        operation: gitcomet_state::model::BranchExistsPromptOperation::CreateBranch,
    };
    let filesystem_conflict = |destination: &str| {
        PopoverKind::FilesystemConflict(FilesystemConflictPrompt {
            prompt_id: 1,
            destination: std::path::PathBuf::from(destination),
            can_merge: false,
            remaining: 0,
            in_directory_merge: false,
        })
    };
    let long = "a-path-segment-without-spaces/".repeat(40);

    for kind in [branch_exists, filesystem_conflict] {
        let mut widths = Vec::new();
        for value in ["short", long.as_str()] {
            open_popover_and_draw(&view, kind(value), cx);
            widths.push(
                cx.debug_bounds("app_popover")
                    .expect("dialog is drawn")
                    .size
                    .width,
            );
        }
        assert_eq!(widths[0], widths[1], "a long value truncates instead");
    }
}

/// An extension's own form for the hosted-dialog test below.
struct HostedForm {
    first: gpui::Entity<components::TextInput>,
    second: gpui::Entity<components::TextInput>,
}

impl gpui::Render for HostedForm {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_col()
            .child(self.first.clone())
            .child(self.second.clone())
    }
}

/// An extension's dialog is a form Tab does not leave: past its Close button
/// Tab wraps to the first field, never onto the window behind the scrim.
#[gpui::test]
fn hosted_extension_dialog_keeps_tab_inside(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
    });
    let form = cx.update(|window, app| {
        let mut input = || {
            app.new(|cx| {
                components::TextInput::new(components::TextInputOptions::default(), window, cx)
            })
        };
        let (first, second) = (input(), input());
        app.new(|_| HostedForm { first, second })
    });
    cx.update(|window, app| {
        let content: gpui::AnyView = form.clone().into();
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_extension_dialog(1, "Form".into(), content, window, cx);
            });
        });
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
        let first = form.read(app).first.read(app).focus_handle();
        window.focus(&first, app);
        let _ = window.draw(app);
    });

    let field = |app: &gpui::App, second: bool| {
        let form = form.read(app);
        let input = if second { &form.second } else { &form.first };
        input.read(app).focus_handle()
    };
    let press = |cx: &mut gpui::VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    };

    press(cx, "tab");
    cx.update(|window, app| {
        assert_window_focus(
            window,
            app,
            field(app, true),
            "Tab reaches the second field",
        );
    });
    press(cx, "tab");
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.tab_scope.contains_focused(window, app)
                && !host.tab_scope.container().is_focused(window)
                && !field(app, false).is_focused(window)
                && !field(app, true).is_focused(window),
            "Tab moves on to the dialog's Close button"
        );
    });
    press(cx, "tab");
    cx.update(|window, app| {
        assert_window_focus(
            window,
            app,
            field(app, false),
            "Tab wraps to the first field",
        );
    });
    press(cx, "shift-tab shift-tab");
    cx.update(|window, app| {
        assert_window_focus(window, app, field(app, true), "Shift-Tab wraps back");
        let form = form.read(app);
        assert_eq!(form.first.read(app).text(), "", "Tab typed nothing");
        assert_eq!(form.second.read(app).text(), "", "Tab typed nothing");
    });
}

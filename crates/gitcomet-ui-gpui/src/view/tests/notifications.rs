//! Notifications: toasts, error routing, crash reports, auth prompts, tooltips.

use super::*;

#[gpui::test]
fn startup_crash_report_is_visible_after_relaunch(cx: &mut gpui::TestAppContext) {
    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(backend);
    let config = GitCometViewConfig::normal(Some(StartupCrashReport {
        issue_url: "https://example.invalid/crash-report".to_string(),
        summary: "WSLg clipboard copy terminated unexpectedly".to_string(),
        crash_log_path: PathBuf::from("/tmp/gitcomet-crash.log"),
    }));
    let (view, cx) = cx.add_window_view(|window, cx| {
        GitCometView::new_with_config(store, events, config, window, cx)
    });

    test_support::redraw(cx);

    assert!(
        cx.debug_bounds("startup_crash_report").is_some(),
        "a recovered crash must render the report notification"
    );
    cx.update(|_window, app| {
        assert!(
            view.read(app).startup_crash_report.is_some(),
            "the recovered report must remain available until ignored"
        );
    });
}

#[gpui::test]
fn ignoring_startup_crash_report_deletes_it_and_hides_notification(cx: &mut gpui::TestAppContext) {
    let recovery_dir = tempfile::tempdir().expect("create recovery state directory");
    let crash_log_path = recovery_dir.path().join("pending-startup-report.log");
    std::fs::write(&crash_log_path, "message=previous crash\n").expect("write crash report");

    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(backend);
    let config = GitCometViewConfig::normal(Some(StartupCrashReport {
        issue_url: "https://example.invalid/crash-report".to_string(),
        summary: "WSLg clipboard copy terminated unexpectedly".to_string(),
        crash_log_path: crash_log_path.clone(),
    }));
    let (view, cx) = cx.add_window_view(|window, cx| {
        GitCometView::new_with_config(store, events, config, window, cx)
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.ignore_startup_crash_report(cx);
        });
    });

    cx.run_until_parked();
    assert!(
        !crash_log_path.exists(),
        "ignoring the crash must delete its persisted report"
    );
    cx.update(|_window, app| {
        assert!(
            view.read(app).startup_crash_report.is_none(),
            "ignoring the crash must hide its notification"
        );
    });
}

#[gpui::test]
fn reporting_startup_crash_keeps_report_and_notification(cx: &mut gpui::TestAppContext) {
    let report_dir = tempfile::tempdir().expect("create report directory");
    let crash_log_path = report_dir.path().join("pending-startup-report.log");
    std::fs::write(&crash_log_path, "message=previous crash\n").expect("write crash report");

    let backend: Arc<dyn GitBackend> = Arc::new(TestBackend);
    let (store, events) = AppStore::new_test(backend);
    let config = GitCometViewConfig::normal(Some(StartupCrashReport {
        issue_url: "https://example.invalid/crash-report".to_string(),
        summary: "previous crash".to_string(),
        crash_log_path: crash_log_path.clone(),
    }));
    let (view, cx) = cx.add_window_view(|window, cx| {
        GitCometView::new_with_config(store, events, config, window, cx)
    });

    // Drive the button's real handler with a stub launcher standing in for the
    // browser, so the assertions below describe a report page that was actually
    // opened rather than a getter that was read.
    let opened = Arc::new(std::sync::Mutex::new(None::<String>));
    let opened_in_launch = Arc::clone(&opened);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.report_startup_crash_report_with(cx, move |url| {
                *opened_in_launch
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(url);
                Ok(())
            });
        });
    });
    cx.run_until_parked();

    assert_eq!(
        opened
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_deref(),
        Some("https://example.invalid/crash-report"),
        "the button must open the URL recorded for the crash"
    );

    assert!(
        crash_log_path.exists(),
        "opening the report page must retain the persisted crash report"
    );
    cx.update(|_window, app| {
        assert!(
            view.read(app).startup_crash_report.is_some(),
            "opening the report page must keep the notification visible"
        );
    });
}

#[test]
fn worktree_tooltip_includes_branch_name() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("main-worktree"),
        },
    );

    repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
        bare: false,
        path: PathBuf::from("linked-worktree"),
        head: None,
        branch: Some("feature/tooltip".to_string()),
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    }]));

    let expanded_key = branch_sidebar::expanded_default_section_storage_key(
        branch_sidebar::SidebarSection::Worktrees.storage_key(),
    )
    .expect("worktrees should support explicit expansion");
    let rows = GitCometView::branch_sidebar_rows_with_collapsed(&repo, &[expanded_key.as_str()]);
    let row = rows
        .iter()
        .find_map(|row| match row {
            BranchSidebarRow::WorktreeItem {
                path,
                branch,
                detached,
                ..
            } => Some(
                branch_sidebar::branch_sidebar_worktree_label(
                    branch.as_ref().map(SharedString::as_ref),
                    *detached,
                    &path.to_string_lossy(),
                )
                .as_ref()
                .to_owned(),
            ),
            _ => None,
        })
        .expect("expected worktree row");

    assert_eq!(row, "feature/tooltip  linked-worktree");
}

#[gpui::test]
fn git_unavailable_open_settings_button_publishes_expected_tooltip(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let next = Arc::new(AppState {
        git_runtime: unavailable_git_runtime_state(),
        ..AppState::test_default()
    });

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&next), cx);
        });
        let _ = window.draw(app);
    });

    let button_center = cx
        .debug_bounds("git_unavailable_open_settings")
        .expect("expected open settings call to action")
        .center();
    cx.simulate_mouse_move(button_center, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);

    assert_eq!(
        test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
        Some("Open Global Settings".to_string())
    );

    let icon_center = cx
        .debug_bounds("git_unavailable_status_icon")
        .expect("expected git unavailable status icon")
        .center();
    cx.simulate_mouse_move(icon_center, None, gpui::Modifiers::default());

    assert_eq!(
        test_support::tooltip_text(cx, &view),
        None,
        "expected the open settings tooltip to clear after leaving the button"
    );
}

#[gpui::test]
fn home_screen_buttons_publish_expected_tooltips(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let _ = window.draw(app);
    });

    let open_center = cx
        .debug_bounds("home_open_repo_action")
        .expect("expected Home open repository button")
        .center();
    cx.simulate_mouse_move(open_center, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
        Some("Open an existing repository".to_string())
    );

    let clone_center = cx
        .debug_bounds("home_clone_repo_action")
        .expect("expected Home clone repository button")
        .center();
    cx.simulate_mouse_move(clone_center, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
        Some("Clone a repository from a URL".to_string())
    );
}

#[gpui::test]
fn closing_popover_clears_truncated_text_tooltip(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    cx.update(|window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| {
            host.open_popover_at(
                PopoverKind::BranchPicker {
                    purpose: BranchPickerPurpose::Checkout,
                },
                point(px(72.0), px(72.0)),
                window,
                cx,
            );
        });

        let tooltip_host = view.read(app).tooltip_host.clone();
        tooltip_host.update(app, |host, cx| {
            host.set_tooltip_text_if_changed(Some("stale popover label".into()), cx);
        });

        popover_host.update(app, |host, cx| host.close_popover(cx));
    });

    assert_eq!(test_support::tooltip_text(cx, &view), None);
}

#[gpui::test]
fn removed_repo_tab_tooltip_does_not_reappear_after_hover_target_disappears(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);

    store_for_assert.dispatch(Msg::OpenRepo(PathBuf::from(
        "/tmp/splash-tooltip-clear-test",
    )));
    wait_until("repository tab to be added", || {
        !store_for_assert.snapshot().repos.is_empty()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| test_support::sync_store_snapshot(this, cx));
    });
    pump_until(cx, "repository tab to render", |cx| {
        cx.debug_bounds("repo_tab_1").is_some()
    });

    let repo_tab_center = cx
        .debug_bounds("repo_tab_1")
        .expect("expected repo tab to be rendered")
        .center();
    cx.simulate_mouse_move(repo_tab_center, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);

    let expected_tooltip = {
        let snapshot = store_for_assert.snapshot();
        let workdir = snapshot
            .repos
            .first()
            .map(|r| r.spec.workdir.clone())
            .unwrap_or_else(|| PathBuf::from("/tmp/splash-tooltip-clear-test"));
        format!(
            "{}\nPull and push counts unknown.",
            path_display::path_display_string(&workdir)
        )
    };
    assert_eq!(
        test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
        Some(expected_tooltip)
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            assert!(
                this.close_active_repo_tab(cx),
                "expected the active repo tab to close"
            );
        });
    });

    wait_until("last repository tab to close", || {
        store_for_assert.snapshot().repos.is_empty()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| test_support::sync_store_snapshot(this, cx));
    });
    pump_until(cx, "removed tab and tooltip to disappear", |cx| {
        cx.debug_bounds("repo_tab_1").is_none() && test_support::tooltip_text(cx, &view).is_none()
    });

    assert_eq!(
        test_support::tooltip_text(cx, &view),
        None,
        "expected repo tab tooltip to clear once its source view is removed"
    );

    let neutral_point = gpui::point(px(700.0), px(500.0));
    cx.simulate_mouse_move(neutral_point, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);

    assert_eq!(
        test_support::tooltip_text(cx, &view),
        None,
        "expected removed repo tab tooltip not to reappear after the mouse stops elsewhere"
    );
}

#[gpui::test]
fn removed_repo_tab_close_tooltip_does_not_reappear_after_hover_target_disappears(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    test_support::redraw(cx);

    store_for_assert.dispatch(Msg::OpenRepo(PathBuf::from(
        "/tmp/splash-close-tooltip-clear-test",
    )));
    wait_until("repository tab to be added", || {
        !store_for_assert.snapshot().repos.is_empty()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| test_support::sync_store_snapshot(this, cx));
    });
    pump_until(cx, "repository tab to render", |cx| {
        cx.debug_bounds("repo_tab_1").is_some()
    });

    let repo_tab_center = cx
        .debug_bounds("repo_tab_1")
        .expect("expected repo tab to be rendered")
        .center();
    cx.simulate_mouse_move(repo_tab_center, None, gpui::Modifiers::default());
    test_support::redraw(cx);

    let close_center = cx
        .debug_bounds("repo_tab_close_1")
        .expect("expected repo tab close button to be rendered while hovering the tab")
        .center();
    cx.simulate_mouse_move(close_center, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);

    assert_eq!(
        test_support::tooltip_text(cx, &view).map(|text| text.to_string()),
        Some("Close repository".to_string())
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            assert!(
                this.close_active_repo_tab(cx),
                "expected the active repo tab to close"
            );
        });
    });

    wait_until("last repository tab to close", || {
        store_for_assert.snapshot().repos.is_empty()
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| test_support::sync_store_snapshot(this, cx));
    });
    pump_until(cx, "removed tab and close tooltip to disappear", |cx| {
        cx.debug_bounds("repo_tab_1").is_none() && test_support::tooltip_text(cx, &view).is_none()
    });

    assert_eq!(
        test_support::tooltip_text(cx, &view),
        None,
        "expected repo tab close tooltip to clear once its source view is removed"
    );

    let neutral_point = gpui::point(px(700.0), px(500.0));
    cx.simulate_mouse_move(neutral_point, None, gpui::Modifiers::default());
    test_support::wait_for_native_tooltip(cx);

    assert_eq!(
        test_support::tooltip_text(cx, &view),
        None,
        "expected removed repo tab close tooltip not to reappear after the mouse stops elsewhere"
    );
}

/// The errors on screen as `(repo, message)`, newest first.
fn error_toasts(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<GitCometView>,
) -> Vec<(Option<RepoId>, String)> {
    cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .error_notices()
            .into_iter()
            .map(|(_, notice)| (notice.repo_id, notice.message.clone()))
            .collect()
    })
}

#[gpui::test]
fn apply_state_snapshot_routes_command_errors_into_error_toasts(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    let error = "Fetch failed".to_string();
    let mut next = AppState::test_default();
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("repo"),
        },
    );
    repo.feedback_mut().last_error = Some(error.clone());
    repo.feedback_mut()
        .push_command_result(gitcomet_state::model::CommandLogEntry {
            kind: gitcomet_state::model::CommandLogKind::Other,
            time: std::time::SystemTime::now(),
            ok: false,
            command: "git fetch".to_string(),
            summary: error.clone(),
            stdout: "".into(),
            stderr: "fatal: test".into(),
            announce_success: true,
            handled_by_prompt: false,
            failure_id: None,
            hook_operation_id: None,
            source: gitcomet_state::model::CommandSource::User,
        });
    next.active_repo = Some(repo_id);
    next.repos.push(repo);
    let next = Arc::new(next);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&next), cx);
        });
    });

    assert_eq!(
        error_toasts(cx, &view),
        vec![(Some(repo_id), error.clone())]
    );
    // A snapshot that repeats nothing new adds nothing.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&next), cx);
        });
    });
    assert_eq!(error_toasts(cx, &view).len(), 1);
}

const WINDOWS_SSH_PASSPHRASE_CHALLENGE: &str = "git@github.com: Permission denied (publickey).\n\
fatal: Could not read from remote repository.\n\
Please make sure you have the correct access rights\n\
and the repository exists.\n\
SSH key passphrase prompt:\n\
Enter passphrase for key 'C:\\Users\\sampo/.ssh/id_ed25519':";

const AUTH_PROMPT_KINDS: [AuthPromptKind; 2] =
    [AuthPromptKind::Passphrase, AuthPromptKind::UsernamePassword];

fn announced_command(summary: &str) -> gitcomet_state::model::CommandLogEntry {
    gitcomet_state::model::CommandLogEntry {
        kind: gitcomet_state::model::CommandLogKind::Other,
        time: std::time::SystemTime::now(),
        ok: true,
        command: "git push".into(),
        summary: summary.into(),
        stdout: "".into(),
        stderr: "".into(),
        announce_success: true,
        handled_by_prompt: false,
        failure_id: None,
        hook_operation_id: None,
        source: gitcomet_state::model::CommandSource::User,
    }
}

#[gpui::test]
fn git_flow_replaces_only_the_current_worktrees_pause_as_the_workflow_advances(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::error::GitFailureId;
    use gitcomet_state::model::{CommandLogEntry, CommandLogKind};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.run_until_parked();
    let pause = |message| CommandLogEntry {
        ok: false,
        kind: CommandLogKind::GitFlow,
        failure_id: Some(GitFailureId::StoppedAtConflicts),
        ..announced_command(message)
    };
    let mut first = open_repo_state_with_workdir("/tmp/flow-primary");
    let mut second = open_repo_state_with_workdir("/tmp/flow-linked");
    second.id = RepoId(2);
    first.feedback_mut().push_command_result(CommandLogEntry {
        kind: CommandLogKind::Other,
        ..pause("Unrelated merge")
    });
    for repo in [&mut first, &mut second] {
        repo.feedback_mut()
            .push_command_result(pause("Conflict in develop"));
    }
    let mut state = AppState {
        active_repo: Some(first.id),
        repos: vec![first, second],
        ..AppState::test_default()
    };
    apply_notification_snapshot(cx, &view, &state);
    assert_eq!(error_toasts(cx, &view).len(), 3);

    state.repos[0]
        .feedback_mut()
        .push_command_result(pause("Conflict in release/2"));
    apply_notification_snapshot(cx, &view, &state);
    assert_eq!(
        error_toasts(cx, &view),
        vec![
            (Some(RepoId(1)), "Conflict in release/2".into()),
            (Some(RepoId(2)), "Conflict in develop".into()),
            (Some(RepoId(1)), "Unrelated merge".into()),
        ]
    );

    let feedback = state.repos[0].feedback_mut();
    feedback.push_command_result(CommandLogEntry {
        kind: CommandLogKind::GitFlowPushFailed,
        ok: false,
        ..announced_command("Push rejected")
    });
    feedback.push_command_result(CommandLogEntry {
        kind: CommandLogKind::GitFlow,
        ..announced_command("Continued")
    });
    apply_notification_snapshot(cx, &view, &state);
    assert_eq!(
        error_toasts(cx, &view),
        vec![
            (Some(RepoId(2)), "Conflict in develop".into()),
            (Some(RepoId(1)), "Unrelated merge".into()),
        ]
    );
}

#[gpui::test]
fn automatic_fetch_results_are_reported_to_consumers_without_notifications(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.run_until_parked();
    let observed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _subscription = cx.update(|_, app| {
        let observed = std::rc::Rc::clone(&observed);
        app.subscribe(&view, move |_, event: &CommandResultShown, _| {
            observed.borrow_mut().push(event.entry.clone());
        })
    });
    let mut repo = open_repo_state_with_workdir("/tmp/quiet-automatic-fetch");
    repo.feedback_mut().last_error = Some("Earlier manual error".into());
    let mut success = announced_command("Fetch: Synchronized");
    success.command = "git fetch --all".into();
    success.source = gitcomet_state::model::CommandSource::Background;
    repo.feedback_mut().push_command_result(success.clone());
    let mut failure = success;
    failure.ok = false;
    failure.summary = "Fetch failed: offline".into();
    failure.stderr = "offline".into();
    repo.feedback_mut().push_command_result(failure);
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    apply_notification_snapshot(cx, &view, &state);
    assert!(all_toasts(cx, &view).is_empty());
    assert!(error_toasts(cx, &view).is_empty());
    let entries = observed.borrow();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].stderr.as_ref(), "offline");
    drop(entries);
    cx.update(|_, app| {
        let view = view.read(app);
        assert!(view.state.auth_prompt.is_none());
        assert_eq!(
            view.state.repos[0].feedback.last_error.as_deref(),
            Some("Earlier manual error")
        );
    });

    state.repos[0]
        .feedback_mut()
        .push_command_result(announced_command("Manual push completed"));
    apply_notification_snapshot(cx, &view, &state);
    assert_eq!(
        all_toasts(cx, &view)
            .into_iter()
            .map(|(_, message)| message)
            .collect::<Vec<_>>(),
        ["Manual push completed"]
    );
}

fn warning(message: &str) -> gitcomet_state::model::AppNotification {
    gitcomet_state::model::AppNotification {
        time: std::time::SystemTime::now(),
        kind: gitcomet_state::model::AppNotificationKind::Warning,
        message: message.into(),
    }
}

#[gpui::test]
fn toasts_follow_feedback_sequences_after_shown_entries_are_dropped(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = open_repo_state_with_workdir("/tmp/acknowledged-feedback");
    for ix in 1..=3 {
        repo.feedback_mut()
            .push_command_result(announced_command(&format!("Pushed {ix}")));
    }
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        notifications: vec![warning("Warning 1")],
        notifications_seq: 1,
        ..AppState::test_default()
    };
    apply_notification_snapshot(cx, &view, &state);

    // The store dropped what the window acknowledged and one more of each
    // arrived meanwhile: both queues got shorter, yet each holds news.
    state.notifications = vec![warning("Warning 2")];
    state.notifications_seq = 2;
    let feedback = state.repos[0].feedback_mut();
    feedback.command_log = vec![announced_command("Pushed 4")];
    feedback.command_log_seq = 4;
    apply_notification_snapshot(cx, &view, &state);
    apply_notification_snapshot(cx, &view, &state);

    let toasts = all_toasts(cx, &view)
        .into_iter()
        .map(|(_, message)| message)
        .collect::<Vec<_>>();
    assert_eq!(
        toasts,
        [
            "Warning 1",
            "Pushed 1",
            "Pushed 2",
            "Pushed 3",
            "Warning 2",
            "Pushed 4"
        ]
    );
}

#[gpui::test]
fn shown_feedback_is_released_with_the_next_store_change(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let store = cx.update(|_window, app| view.read(app).store.clone());
    // Still opening, so the view requests no loads that would add feedback.
    let repo_id = RepoId(1);
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: PathBuf::from("/tmp/released-feedback"),
        },
    );
    repo.feedback_mut()
        .push_command_result(announced_command("Pushed"));
    repo.feedback_mut()
        .push_diagnostic(gitcomet_state::model::DiagnosticEntry {
            time: std::time::SystemTime::now(),
            kind: DiagnosticKind::Error,
            message: "Disk full".into(),
        });
    store.replace_snapshot_for_test(Arc::new(AppState {
        active_repo: Some(repo_id),
        repos: vec![repo],
        notifications: vec![warning("Low on space")],
        notifications_seq: 1,
        ..AppState::test_default()
    }));
    let show_store_state = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| test_support::sync_store_snapshot(this, cx));
        });
        test_support::drain_store_worker(&view, cx);
    };
    let queued = |store: &AppStore| {
        let state = store.snapshot();
        let feedback = &state.repos[0].feedback;
        state
            .notifications
            .iter()
            .map(|notification| notification.message.clone())
            .chain(feedback.diagnostics.iter().map(|d| d.message.clone()))
            .chain(feedback.command_log.iter().map(|e| e.summary.clone()))
            .collect::<Vec<_>>()
    };

    show_store_state(cx);
    let shown = ["Low on space", "Pushed", "Disk full"];
    assert_eq!(
        all_toasts(cx, &view)
            .into_iter()
            .map(|(_, message)| message)
            .collect::<Vec<_>>(),
        shown
    );

    // The store applies the acknowledgement with its next change.
    store.dispatch(Msg::ReportError {
        repo_id: Some(repo_id),
        message: "Disk still full".into(),
    });
    test_support::drain_store_worker(&view, cx);
    let after_report = queued(&store);
    assert!(
        shown
            .iter()
            .all(|message| !after_report.iter().any(|queued| queued == message)),
        "shown feedback is still queued: {after_report:?}"
    );
    assert!(
        after_report
            .iter()
            .any(|queued| queued == "Disk still full"),
        "newer feedback was dropped: {after_report:?}"
    );

    show_store_state(cx);
    assert_eq!(
        error_toasts(cx, &view),
        vec![
            (Some(repo_id), "Disk still full".to_string()),
            (Some(repo_id), "Disk full".to_string()),
        ]
    );
    store.dispatch(Msg::DismissRepoError { repo_id });
    test_support::drain_store_worker(&view, cx);
    let after_dismiss = queued(&store);
    assert!(
        !after_dismiss
            .iter()
            .any(|queued| queued == "Disk still full"),
        "shown feedback is still queued: {after_dismiss:?}"
    );
}

fn auth_challenge(kind: AuthPromptKind) -> &'static str {
    match kind {
        AuthPromptKind::Passphrase => WINDOWS_SSH_PASSPHRASE_CHALLENGE,
        AuthPromptKind::UsernamePassword => {
            "fatal: Authentication failed for 'https://example.com/private/repo.git/'"
        }
        AuthPromptKind::HostVerification => unreachable!("these tests require credential input"),
    }
}

fn auth_rejection(kind: AuthPromptKind) -> &'static str {
    match kind {
        AuthPromptKind::Passphrase => "The passphrase could not unlock this key. Try again.",
        AuthPromptKind::UsernamePassword => "The username or password was not accepted. Try again.",
        AuthPromptKind::HostVerification => unreachable!("these tests require credential input"),
    }
}

fn auth_pull_attempt(kind: AuthPromptKind) -> gitcomet_state::model::CommandLogEntry {
    let challenge = auth_challenge(kind);
    gitcomet_state::model::CommandLogEntry {
        kind: gitcomet_state::model::CommandLogKind::Pull,
        time: std::time::SystemTime::UNIX_EPOCH,
        ok: false,
        command: "git -c fetch.pruneTags=false pull --no-prune -- origin refs/heads/main".into(),
        summary: format!("Pull failed:\n\n{challenge}"),
        stdout: "".into(),
        stderr: challenge.into(),
        announce_success: true,
        handled_by_prompt: true,
        failure_id: None,
        hook_operation_id: None,
        source: gitcomet_state::model::CommandSource::User,
    }
}

fn auth_pull_state(kind: AuthPromptKind) -> AppState {
    let mut repo = open_repo_state_with_workdir("/tmp/auth-pull-notifications");
    repo.feedback_mut()
        .push_command_result(auth_pull_attempt(kind));
    AppState {
        active_repo: Some(repo.id),
        auth_prompt: Some(AuthPromptState {
            generation: 1,
            challenge: None,
            status: AuthPromptStatus::AwaitingInput,
            kind,
            output: Some(auth_challenge(kind).into()),
            operation: AuthRetryOperation::RepoCommand {
                repo_id: repo.id,
                command: gitcomet_state::msg::RepoCommandKind::Pull {
                    mode: PullMode::Default,
                },
            },
        }),
        repos: vec![repo],
        ..AppState::test_default()
    }
}

fn successful_pull_attempt() -> gitcomet_state::model::CommandLogEntry {
    gitcomet_state::model::CommandLogEntry {
        time: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1),
        ok: true,
        summary: "Pull: Fast-forwarded".into(),
        stdout: "Updating 1111111..2222222\nFast-forward\n".into(),
        stderr: "".into(),
        handled_by_prompt: false,
        ..auth_pull_attempt(AuthPromptKind::Passphrase)
    }
}

fn apply_notification_snapshot(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    state: &AppState,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::new(state.clone()), cx);
        });
    });
}

fn all_toasts(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> Vec<(components::ToastKind, String)> {
    cx.update(|_window, app| view.read(app).toast_host.read(app).toasts_for_tests(app))
}

fn first_auth_input(view: &GitCometView, kind: AuthPromptKind) -> Entity<components::TextInput> {
    if kind == AuthPromptKind::UsernamePassword {
        view.auth_prompt_username_input.clone()
    } else {
        view.auth_prompt_secret_input.clone()
    }
}

/// Moves the keyboard to the diff panel, somewhere that is not a text field.
fn focus_diff_panel(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
) -> gpui::FocusHandle {
    cx.update(|window, app| {
        let focus = view
            .read(app)
            .diff_renderer
            .read(app)
            .diff_panel_focus_handle
            .clone();
        window.focus(&focus, app);
        focus
    })
}

#[gpui::test]
fn authentication_prompt_focuses_first_input_before_typing(cx: &mut gpui::TestAppContext) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, _app| window.activate());
        cx.run_until_parked();

        apply_notification_snapshot(cx, &view, &auth_pull_state(kind));
        test_support::redraw(cx);
        let input = cx.update(|_window, app| first_auth_input(view.read(app), kind));
        cx.update(|window, app| {
            assert!(
                window.is_window_active(),
                "typing requires an active window"
            );
            assert!(
                input.read(app).focus_handle().is_focused(window),
                "a new {kind:?} prompt must be ready to type into"
            );
        });

        cx.simulate_input("credential-input");
        cx.update(|_window, app| {
            assert_eq!(
                input.read(app).text(),
                "credential-input",
                "typing without clicking must enter the first {kind:?} field"
            );
        });
    }
}

/// Tab and Shift-Tab move between the prompt's fields and buttons and wrap
/// round them, as in a browser's sign-in form, typing nothing.
#[gpui::test]
fn authentication_prompt_tabs_between_its_fields_and_buttons(cx: &mut gpui::TestAppContext) {
    for kind in [AuthPromptKind::UsernamePassword, AuthPromptKind::Passphrase] {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            window.activate();
        });
        cx.run_until_parked();
        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);

        let (username, secret) = cx.update(|_window, app| {
            let view = view.read(app);
            (
                view.auth_prompt_username_input.read(app).focus_handle(),
                view.auth_prompt_secret_input.read(app).focus_handle(),
            )
        });
        let fields: Vec<_> = match kind {
            AuthPromptKind::UsernamePassword => vec![username.clone(), secret.clone()],
            _ => vec![secret.clone()],
        };
        let press = |cx: &mut gpui::VisualTestContext, key: &str| {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            test_support::redraw(cx);
        };
        let on_a_button = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, app| {
                let scope = &view.read(app).auth_prompt_tab_scope;
                scope.contains_focused(window, app)
                    && !scope.container().is_focused(window)
                    && !username.is_focused(window)
                    && !secret.is_focused(window)
            })
        };

        cx.update(|window, _| assert!(fields[0].is_focused(window), "{kind:?}: first field"));
        for field in &fields[1..] {
            press(cx, "tab");
            cx.update(|window, _| assert!(field.is_focused(window), "{kind:?}: next field"));
        }
        // Confirm, then Cancel.
        for _ in 0..2 {
            press(cx, "tab");
            assert!(on_a_button(cx), "{kind:?}: Tab moves on to the buttons");
        }
        press(cx, "tab");
        cx.update(|window, _| {
            assert!(
                fields[0].is_focused(window),
                "{kind:?}: Tab wraps to the first field"
            )
        });
        press(cx, "shift-tab");
        assert!(on_a_button(cx), "{kind:?}: Shift-Tab wraps back to Cancel");

        cx.update(|_window, app| {
            let view = view.read(app);
            assert_eq!(view.auth_prompt_username_input.read(app).text(), "");
            assert_eq!(view.auth_prompt_secret_input.read(app).text(), "");
        });

        // While the answer is checked Confirm is disabled: Tab passes over it,
        // from the last field to Cancel and round to the first.
        state.auth_prompt.as_mut().unwrap().status = AuthPromptStatus::Validating;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        cx.update(|window, app| window.focus(fields.last().unwrap(), app));
        test_support::redraw(cx);
        press(cx, "tab");
        assert!(
            on_a_button(cx),
            "{kind:?}: Tab reaches Cancel while checking"
        );
        press(cx, "tab");
        cx.update(|window, _| {
            assert!(
                fields[0].is_focused(window),
                "{kind:?}: Cancel is the only button while checking"
            )
        });
    }
}

#[gpui::test]
fn authentication_prompt_preserves_user_focus_on_redraw_and_unrelated_snapshot(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, _app| window.activate());
        cx.run_until_parked();
        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        let input = cx.update(|_window, app| first_auth_input(view.read(app), kind));
        cx.simulate_input("partly-entered-credential");

        let other_focus = focus_diff_panel(cx, &view);
        test_support::redraw(cx);
        assert!(
            cx.update(|window, _app| other_focus.is_focused(window)),
            "redrawing an existing {kind:?} prompt must preserve the user's focus"
        );

        state.repos[0]
            .feedback_mut()
            .push_command_result(successful_pull_attempt());
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(
            cx.update(|window, _app| other_focus.is_focused(window)),
            "an unrelated repository update must not refocus the {kind:?} prompt"
        );
        cx.update(|_window, app| {
            assert_eq!(
                input.read(app).text(),
                "partly-entered-credential",
                "the existing {kind:?} prompt must retain its input across updates"
            );
        });
    }
}

#[gpui::test]
fn validating_authentication_prompt_preserves_focus_and_rejection_refocuses_input(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, _app| window.activate());
        cx.run_until_parked();
        let mut state = auth_pull_state(kind);
        let mut prompt = state.auth_prompt.take().unwrap();
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        let input = cx.update(|_window, app| first_auth_input(view.read(app), kind));
        let other_focus = focus_diff_panel(cx, &view);

        // The first delivered snapshot can already be checking a submitted secret.
        prompt.status = AuthPromptStatus::Validating;
        state.auth_prompt = Some(prompt);
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(
            cx.update(|window, _app| other_focus.is_focused(window)),
            "a validating {kind:?} prompt must not steal focus"
        );
        cx.update(|_window, app| {
            assert!(
                view.read(app)
                    .auth_prompt_secret_input
                    .read(app)
                    .is_read_only()
            );
            assert!(input.read(app).is_read_only());
        });

        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.generation += 1;
        prompt.status = AuthPromptStatus::Rejected {
            message: auth_rejection(kind).into(),
        };
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        cx.update(|window, app| {
            let input = input.read(app);
            assert!(!input.is_read_only());
            assert!(input.text().is_empty());
            assert!(
                input.focus_handle().is_focused(window),
                "a rejected {kind:?} attempt with a new generation must focus the retry input"
            );
        });
        cx.simulate_input("corrected-credential");
        cx.update(|_window, app| {
            assert_eq!(input.read(app).text(), "corrected-credential");
        });
    }
}

#[gpui::test]
fn dismissed_authentication_prompt_returns_focus_it_took(cx: &mut gpui::TestAppContext) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        cx.update(|window, _app| window.activate());
        cx.run_until_parked();
        let mut state = auth_pull_state(kind);
        let prompt = state.auth_prompt.take();
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        let diff_focus = focus_diff_panel(cx, &view);

        state.auth_prompt = prompt;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        let input = cx.update(|_window, app| first_auth_input(view.read(app), kind));
        assert!(cx.update(|window, app| input.read(app).focus_handle().is_focused(window)));

        // Escape dismisses the prompt; the store then publishes it as gone.
        cx.update(|_window, app| view.update(app, |view, cx| view.cancel_auth_prompt(cx)));
        state.auth_prompt = None;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(
            cx.update(|window, _app| diff_focus.is_focused(window)),
            "dismissing the {kind:?} prompt must return focus to where it was"
        );
    }
}

#[gpui::test]
fn pull_authentication_announces_only_the_successful_retry(cx: &mut gpui::TestAppContext) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        assert!(all_toasts(cx, &view).is_empty());

        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        assert!(
            all_toasts(cx, &view).is_empty(),
            "the challenge is recoverable"
        );

        state.auth_prompt = None;
        apply_notification_snapshot(cx, &view, &state);
        assert!(
            all_toasts(cx, &view).is_empty(),
            "submitting must not reveal an old error"
        );

        state.repos[0]
            .feedback_mut()
            .push_command_result(successful_pull_attempt());
        apply_notification_snapshot(cx, &view, &state);
        apply_notification_snapshot(cx, &view, &state);
        assert_eq!(
            all_toasts(cx, &view),
            vec![(
                components::ToastKind::Success,
                "Pull: Fast-forwarded".into()
            )]
        );
        assert!(error_toasts(cx, &view).is_empty());
        cx.update(|_window, app| {
            let state = &view.read(app).state;
            assert_eq!(state.repos[0].feedback.command_log.len(), 2);
            assert_eq!(
                state.repos[0].feedback.command_log[0].stderr.as_ref(),
                auth_challenge(kind)
            );
            assert!(
                !state.repos[0].feedback.command_log[0].ok,
                "keep the real exit result in the log"
            );
        });
    }
}

#[gpui::test]
fn coalesced_authentication_and_success_snapshots_do_not_revive_the_challenge(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        state.auth_prompt = None;
        state.repos[0]
            .feedback_mut()
            .push_command_result(successful_pull_attempt());

        // The UI never received the prompt or retry-in-flight snapshots.
        apply_notification_snapshot(cx, &view, &state);
        assert_eq!(
            all_toasts(cx, &view),
            vec![(
                components::ToastKind::Success,
                "Pull: Fast-forwarded".into()
            )]
        );
        assert!(error_toasts(cx, &view).is_empty());
    }
}

#[gpui::test]
fn rejected_credentials_and_prompt_cancellation_do_not_accumulate_error_toasts(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        let mut prompt = state.auth_prompt.take().unwrap();
        apply_notification_snapshot(cx, &view, &state);

        let mut rejected = auth_pull_attempt(kind);
        rejected.time += Duration::from_secs(1);
        state.repos[0].feedback_mut().push_command_result(rejected);
        prompt.generation += 1;
        prompt.status = AuthPromptStatus::Rejected {
            message: auth_rejection(kind).into(),
        };
        state.auth_prompt = Some(prompt);
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(
            cx.debug_bounds("auth_prompt_error").is_some(),
            "rejected {kind:?} credentials must show an inline error"
        );
        assert!(
            all_toasts(cx, &view).is_empty(),
            "rejected credentials belong in the prompt"
        );

        state.auth_prompt = None;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_confirm").is_none());
        assert!(
            all_toasts(cx, &view).is_empty(),
            "cancelling does not expose either failed attempt"
        );
    }
}

#[gpui::test]
fn authentication_validation_rejection_and_new_generation_clear_stale_input(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.auth_prompt_username_input
                    .update(cx, |input, cx| input.set_text("alice", cx));
                this.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("wrong-secret", cx));
                this.try_auth_prompt_submit(cx);
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
                assert_eq!(this.auth_prompt_submitted_generation, Some(1));
            });
        });
        state.auth_prompt.as_mut().unwrap().status = AuthPromptStatus::Validating;
        apply_notification_snapshot(cx, &view, &state);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.try_auth_prompt_submit(cx);
                assert!(
                    this.auth_prompt_input_error.is_none(),
                    "validation cannot be submitted twice"
                );
            });
        });

        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.status = AuthPromptStatus::Rejected {
            message: auth_rejection(kind).into(),
        };
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_error").is_some());
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                assert!(this.auth_prompt_submitted_generation.is_none());
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
                this.auth_prompt_username_input
                    .update(cx, |input, cx| input.set_text("alice", cx));
                this.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("corrected-secret", cx));
                this.try_auth_prompt_submit(cx);
                assert_eq!(this.auth_prompt_submitted_generation, Some(1));
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
            });
        });

        // The same operation and prompt text can represent another challenge.
        state.auth_prompt.as_mut().unwrap().generation = 2;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                assert_eq!(this.auth_prompt_key, Some(2));
                assert!(this.auth_prompt_submitted_generation.is_none());
                this.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("cancelled-secret", cx));
                this.cancel_auth_prompt(cx);
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
            });
        });
        assert!(all_toasts(cx, &view).is_empty());
    }
}

#[gpui::test]
fn rejected_auth_prompt_shows_what_git_printed(cx: &mut gpui::TestAppContext) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.generation = 2;
        prompt.status = AuthPromptStatus::Rejected {
            message: auth_rejection(kind).into(),
        };
        prompt.output = Some("remote: Password authentication is not supported.".into());
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_error").is_some());
        assert!(
            cx.debug_bounds("auth_prompt_details_scroll").is_some(),
            "rejected {kind:?} credentials must still show git's output"
        );

        // The pane shows the output, not the inline rejection message.
        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.generation = 3;
        prompt.output = None;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_error").is_some());
        assert!(cx.debug_bounds("auth_prompt_details_scroll").is_none());

        // Without output, a challenge still explains the prompt.
        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.generation = 4;
        prompt.challenge = Some(gitcomet_core::auth::AuthChallenge::from_prompt(
            gitcomet_core::auth::GitAuthKind::UsernamePassword,
            "Password for 'https://example.com':",
        ));
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_details_scroll").is_some());
    }
}

#[gpui::test]
fn repeated_auth_rejection_reenables_input_when_validation_snapshot_is_skipped(
    cx: &mut gpui::TestAppContext,
) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        let prompt = state.auth_prompt.as_mut().unwrap();
        prompt.generation = 2;
        prompt.status = AuthPromptStatus::Rejected {
            message: auth_rejection(kind).into(),
        };
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);

        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.auth_prompt_username_input
                    .update(cx, |input, cx| input.set_text("alice", cx));
                this.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("another-wrong-secret", cx));
                this.try_auth_prompt_submit(cx);
                assert_eq!(this.auth_prompt_submitted_generation, Some(2));
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
            });
        });
        test_support::redraw(cx);
        cx.update(|_window, app| {
            assert!(
                view.read(app)
                    .auth_prompt_secret_input
                    .read(app)
                    .is_read_only()
            );
        });

        // Only the attempt identity changes: the UI never receives Validating,
        // and the repeated rejection has exactly the same reason and challenge.
        state.auth_prompt.as_mut().unwrap().generation = 3;
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("auth_prompt_error").is_some());
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                assert_eq!(this.auth_prompt_key, Some(3));
                assert!(this.auth_prompt_submitted_generation.is_none());
                assert!(!this.auth_prompt_secret_input.read(cx).is_read_only());
                assert!(!this.auth_prompt_username_input.read(cx).is_read_only());
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
                this.auth_prompt_username_input
                    .update(cx, |input, cx| input.set_text("alice", cx));
                this.auth_prompt_secret_input
                    .update(cx, |input, cx| input.set_text("corrected-secret", cx));
                this.try_auth_prompt_submit(cx);
                assert_eq!(this.auth_prompt_submitted_generation, Some(3));
                assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
            });
        });
        assert!(all_toasts(cx, &view).is_empty());
    }
}

#[gpui::test]
fn genuine_retry_failures_still_produce_error_toasts(cx: &mut gpui::TestAppContext) {
    for kind in AUTH_PROMPT_KINDS {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut state = auth_pull_state(kind);
        apply_notification_snapshot(cx, &view, &state);
        state.auth_prompt = None;

        for (command_kind, command, summary) in [
            (
                gitcomet_state::model::CommandLogKind::Pull,
                "git pull --no-prune -- origin refs/heads/main",
                "Pull timed out: Connection timed out",
            ),
            (
                gitcomet_state::model::CommandLogKind::Other,
                "git push",
                "Push failed: ! [rejected] main -> main (fetch first)",
            ),
        ] {
            state.repos[0].feedback_mut().push_command_result(
                gitcomet_state::model::CommandLogEntry {
                    kind: command_kind,
                    command: command.into(),
                    summary: summary.into(),
                    stderr: summary.into(),
                    handled_by_prompt: false,
                    ..auth_pull_attempt(kind)
                },
            );
            apply_notification_snapshot(cx, &view, &state);
            assert_eq!(
                error_toasts(cx, &view)[0],
                (Some(RepoId(1)), summary.into())
            );
        }
        assert_eq!(error_toasts(cx, &view).len(), 2);
    }
}

#[gpui::test]
fn pull_reconcile_prompt_recognizes_full_command_arguments(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = auth_pull_state(AuthPromptKind::Passphrase);
    state.auth_prompt = None;
    let entry = &mut state.repos[0].feedback_mut().command_log[0];
    entry.command = "git -c fetch.pruneTags=false -C /tmp/repo pull --ff-only --no-prune -- origin refs/heads/main".into();
    entry.handled_by_prompt = false;
    entry.failure_id = Some(gitcomet_core::error::GitFailureId::CommandFailed);
    entry.summary = "Pull failed".into();
    entry.stderr = "fatal: Not possible to fast-forward, aborting.".into();
    apply_notification_snapshot(cx, &view, &state);
    test_support::redraw(cx);
    assert!(cx.debug_bounds("pull_reconcile_merge").is_some());
    assert!(cx.debug_bounds("pull_reconcile_rebase").is_some());
}

#[gpui::test]
fn pull_recovery_ignores_other_commands_and_timeouts(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::error::GitFailureId;
    use gitcomet_state::model::CommandLogKind;

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = auth_pull_state(AuthPromptKind::Passphrase);
    state.auth_prompt = None;
    let mut entry = auth_pull_attempt(AuthPromptKind::Passphrase);
    entry.command = "git pull-looking-command".into();
    entry.handled_by_prompt = false;
    entry.kind = CommandLogKind::Other;
    entry.failure_id = Some(GitFailureId::WorktreeWouldBeOverwritten);
    assert!(
        ErrorReport::command_failure(RepoId(1), &entry)
            .actions
            .is_empty()
    );

    for (kind, failure_id) in [
        (CommandLogKind::Other, GitFailureId::CommandFailed),
        (CommandLogKind::Pull, GitFailureId::Timeout),
    ] {
        entry.kind = kind;
        entry.failure_id = Some(failure_id);
        entry.stderr = "fatal: Not possible to fast-forward, aborting.".into();
        state.repos[0]
            .feedback_mut()
            .push_command_result(entry.clone());
        apply_notification_snapshot(cx, &view, &state);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("pull_reconcile_merge").is_none());
    }
}

#[gpui::test]
fn pull_blocked_after_authentication_has_one_actionable_failure_and_no_stale_prompt(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = auth_pull_state(AuthPromptKind::Passphrase);
    apply_notification_snapshot(cx, &view, &state);
    test_support::redraw(cx);
    assert!(cx.debug_bounds("auth_prompt_confirm").is_some());

    state.auth_prompt = None;
    state.repos[0]
        .feedback_mut()
        .push_command_result(gitcomet_state::model::CommandLogEntry {
            summary: "Pull failed".into(),
            stderr: "error: Your local changes to the following files would be overwritten by merge:\n\tREADME.md\nAborting".into(),
            handled_by_prompt: false,
            failure_id: Some(gitcomet_core::error::GitFailureId::WorktreeWouldBeOverwritten),
            ..auth_pull_attempt(AuthPromptKind::Passphrase)
        });
    apply_notification_snapshot(cx, &view, &state);
    test_support::redraw(cx);
    assert!(cx.debug_bounds("auth_prompt_confirm").is_none());
    cx.update(|_window, app| {
        let notices = view.read(app).toast_host.read(app).error_notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].1.text.summary, "Pull blocked by local changes");
        assert_eq!(
            notices[0].1.actions,
            vec![ErrorAction::ReviewLocalChanges { repo_id: RepoId(1) }]
        );
    });
}

#[gpui::test]
fn authentication_owned_hook_attempts_are_quiet_even_without_the_prompt_snapshot(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut state = auth_pull_state(AuthPromptKind::Passphrase);
    state.auth_prompt = None;
    let operation_id = GitOperationId(1);
    state.repos[0].feedback_mut().command_log[0].hook_operation_id = Some(operation_id);
    state.repos[0].feedback_mut().command_log[0].command = "git push".into();
    state.repos[0].feedback_mut().command_log[0].kind =
        gitcomet_state::model::CommandLogKind::Other;
    state.repos[0].feedback_mut().command_log[0].summary =
        format!("Push failed:\n\n{WINDOWS_SSH_PASSPHRASE_CHALLENGE}");
    state.repos[0]
        .feedback_mut()
        .hook_activity
        .push(GitHookOperation {
            id: operation_id,
            label: "Push".into(),
            context: None,
            time: std::time::SystemTime::UNIX_EPOCH,
            duration: Some(Duration::from_secs(1)),
            status: GitHookOperationStatus::Failed,
            handled_by_prompt: true,
            hooks: vec![gitcomet_state::model::GitHookRun {
                id: gitcomet_core::git_operation::HookExecutionId {
                    sid: "auth-test".into(),
                    child_id: 1,
                },
                name: "pre-push".into(),
                status: GitHookRunStatus::Failed,
                exit_code: Some(1),
                duration: Some(Duration::from_secs(1)),
            }],
            output: Default::default(),
            output_bytes: 0,
            output_truncated: false,
            latest_line: String::new(),
            command: None,
            command_started: true,
            transfer: None,
            progress_lane: false,
            progress: None,
        });

    apply_notification_snapshot(cx, &view, &state);
    apply_notification_snapshot(cx, &view, &state);
    assert!(
        all_toasts(cx, &view).is_empty(),
        "neither completion path announces an auth challenge"
    );
}

#[gpui::test]
fn one_failure_recorded_twice_is_one_error(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    let message = "Failed to persist session state while opening: disk full".to_string();
    let mut next = AppState::test_default();
    let mut repo = open_repo_state_with_workdir("/tmp/persist-repo");
    repo.feedback_mut()
        .push_diagnostic(gitcomet_state::model::DiagnosticEntry {
            time: std::time::SystemTime::now(),
            kind: DiagnosticKind::Error,
            message: message.clone(),
        });
    next.push_notification(gitcomet_state::model::AppNotification {
        time: std::time::SystemTime::now(),
        kind: gitcomet_state::model::AppNotificationKind::Error,
        message: message.clone(),
    });
    next.active_repo = Some(repo_id);
    next.repos.push(repo);
    let next = Arc::new(next);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&next), cx);
        });
    });

    let counts = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .error_notices()
            .into_iter()
            .map(|(_, notice)| (notice.message.clone(), notice.count))
            .collect::<Vec<_>>()
    });
    assert_eq!(counts, vec![(message, 1)]);
}

#[gpui::test]
fn apply_state_snapshot_routes_clone_progress_errors_into_global_error_toasts(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut next = AppState {
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    };
    next.repos
        .push(open_repo_state_with_workdir("/tmp/existing-active-repo"));
    next.clone = Some(gitcomet_state::model::CloneOpState {
        url: Arc::<str>::from("git@github.com:private/repo.git"),
        dest: Arc::new(PathBuf::from("/tmp/private-repo")),
        status: gitcomet_state::model::CloneOpStatus::FinishedErr(
            "Clone failed:\n\ngit@github.com: Permission denied (publickey).".to_string(),
        ),
        progress: gitcomet_state::model::CloneProgressMeter::default(),
        seq: 1,
        output_tail: std::collections::VecDeque::new(),
    });
    let next = Arc::new(next);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&next), cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(
        error_toasts(cx, &view),
        vec![(
            None,
            "Clone failed:\n\ngit@github.com: Permission denied (publickey).".to_string()
        )]
    );
}

/// Saves the window after a clone that fetched its repository and failed
/// after that, under the notice that says so: once as Git leaves it where
/// the checkout failed, every file a staged deletion, and once whole,
/// where a hook failed after the checkout.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders the kept clone's notice using the native text backend and a GPU"]
fn kept_clone_notice_visual_capture() {
    const WITHOUT_ITS_FILES: &str = "Repository cloned, but its files could not be checked out\n\n\
         It is open without its files. Fix what Git reports, then use Reset hard on its latest commit.\n\n\
         \x20   git clone https://example.com/team/example.git /home/someone/src/example\n\n\
         \x20   Cloning into '/home/someone/src/example'...\n\
         \x20   error: external filter 'git-lfs filter-process' failed\n\
         \x20   fatal: a.bin: smudge filter lfs failed\n\
         \x20   warning: Clone succeeded, but checkout failed.\n\
         \x20   You can inspect what was checked out with 'git status'\n\
         \x20   and retry with 'git restore --source=HEAD :/'\n\
         \x20   Git signed in as alice through Example Forge.";
    const WHOLE: &str = "Repository cloned, but Git reported an error afterwards\n\n\
         It is open with its files. Git's report says what failed after the checkout.\n\n\
         \x20   git clone https://example.com/team/example.git /home/someone/src/example\n\n\
         \x20   Cloning into '/home/someone/src/example'...\n\
         \x20   git-lfs: command not found\n\
         \x20   error: hook 'post-checkout' failed";
    let mut cx = test_support::capture_context();
    let directory = std::env::var_os("GITCOMET_KEPT_CLONE_PREVIEWS").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/kept-clone-preview"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&directory).unwrap();
    let file = |path: &str, kind| FileStatus {
        path: PathBuf::from(path),
        kind,
        conflict: None,
        submodule: None,
    };
    let state = |whole: bool| {
        let mut repo = open_repo_state_with_workdir("/home/someone/src/example");
        let (staged, unstaged) = if whole {
            (Vec::new(), Vec::new())
        } else {
            (
                vec![
                    file(".gitattributes", FileStatusKind::Deleted),
                    file("a.bin", FileStatusKind::Deleted),
                    file("readme.txt", FileStatusKind::Deleted),
                ],
                vec![file(".gitattributes", FileStatusKind::Untracked)],
            )
        };
        repo.staged_status = Loadable::Ready(Arc::new(staged));
        repo.worktree_status = Loadable::Ready(Arc::new(unstaged));
        let mut state = AppState {
            active_repo: Some(RepoId(1)),
            ..AppState::test_default()
        };
        state.repos.push(repo);
        state.clone = Some(gitcomet_state::model::CloneOpState {
            url: Arc::<str>::from("https://example.com/team/example.git"),
            dest: Arc::new(PathBuf::from("/home/someone/src/example")),
            status: gitcomet_state::model::CloneOpStatus::FinishedErr(
                if whole { WHOLE } else { WITHOUT_ITS_FILES }.to_string(),
            ),
            progress: gitcomet_state::model::CloneProgressMeter::default(),
            seq: 1,
            output_tail: std::collections::VecDeque::new(),
        });
        Arc::new(state)
    };
    for (size_name, percent, size) in [
        ("laptop", 100, gpui::size(px(1280.0), px(800.0))),
        (
            "smallest",
            100,
            crate::app::main_window_min_size_for_percent(100),
        ),
        (
            "smallest",
            200,
            crate::app::main_window_min_size_for_percent(200),
        ),
    ] {
        for (theme_name, theme, whole) in [
            ("dark", AppTheme::gitcomet_dark(), false),
            ("light", AppTheme::gitcomet_light(), false),
            ("dark", AppTheme::gitcomet_dark(), true),
            ("light", AppTheme::gitcomet_light(), true),
        ] {
            cx.update(|app| crate::ui_scale::set_default(app, percent));
            let (store, events) = AppStore::new_test(Arc::new(TestBackend));
            let handle = cx
                .open_window(size, |window, app| {
                    app.new(|cx| GitCometView::new(store.clone(), events, None, window, cx))
                })
                .unwrap();
            let draw = |cx: &mut gpui::HeadlessAppContext| {
                cx.run_until_parked();
                cx.update_window(handle.into(), |_, window, app| {
                    window.refresh();
                    let _ = window.draw(app);
                })
                .unwrap();
            };
            handle
                .update(&mut cx, |view, window, cx| {
                    view.set_theme(theme, cx);
                    view.apply_ui_scale_percent(percent, window, cx);
                    crate::ui_scale::apply_to_window(window, percent);
                })
                .unwrap();
            draw(&mut cx);
            handle
                .update(&mut cx, |view, _window, cx| {
                    test_support::push_test_state(view, state(whole), cx);
                })
                .unwrap();
            draw(&mut cx);
            // The notice slides in over a few frames.
            cx.advance_clock(std::time::Duration::from_secs(1));
            draw(&mut cx);
            let notices = handle
                .update(&mut cx, |view, _window, cx| {
                    view.toast_host.read(cx).error_notices().len()
                })
                .unwrap();
            assert_eq!(notices, 1, "the kept clone's notice is up");
            cx.capture_screenshot(handle.into())
                .unwrap()
                .save(directory.join(format!(
                    "{}-{size_name}-{theme_name}-{percent}.png",
                    if whole { "whole" } else { "without-files" }
                )))
                .unwrap();
        }
    }
}

#[gpui::test]
fn try_auth_prompt_submit_passphrase_without_secret_shows_inline_error(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("Enter passphrase".to_string()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "git@example.com:repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    let state = Arc::new(state);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&state), cx);
            this.try_auth_prompt_submit(cx);
        });
    });

    assert!(error_toasts(cx, &view).is_empty());
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app).auth_prompt_input_error.as_deref(),
            Some("Passphrase is required.")
        );
    });
}

#[gpui::test]
fn try_auth_prompt_submit_passphrase_dispatches_submit(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("Enter passphrase".to_string()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "git@example.com:repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    let state = Arc::new(state);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&state), cx);
            this.auth_prompt_secret_input
                .update(cx, |input, cx| input.set_text("my-passphrase", cx));
            this.try_auth_prompt_submit(cx);
            assert!(this.auth_prompt_secret_input.read(cx).text().is_empty());
            assert_eq!(this.auth_prompt_submitted_generation, Some(1));
            this.try_auth_prompt_submit(cx);
            assert!(
                this.auth_prompt_input_error.is_none(),
                "a second submit is ignored while validation starts"
            );
        });
    });

    wait_until(
        "auth prompt should be cleared after successful submit",
        || store_for_assert.snapshot().auth_prompt.is_none(),
    );
}

#[gpui::test]
fn try_auth_prompt_submit_username_password_empty_username_shows_inline_error(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "https://example.com/repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    let state = Arc::new(state);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&state), cx);
            this.auth_prompt_secret_input
                .update(cx, |input, cx| input.set_text("token-123", cx));
            this.try_auth_prompt_submit(cx);
        });
    });

    assert!(error_toasts(cx, &view).is_empty());
    cx.update(|_window, app| {
        assert_eq!(
            view.read(app).auth_prompt_input_error.as_deref(),
            Some("Username is required.")
        );
    });
}

#[gpui::test]
fn try_auth_prompt_submit_username_password_dispatches_submit(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let store_for_assert = store.clone();
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("auth required".to_string()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "https://example.com/repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    let state = Arc::new(state);

    cx.update(|window, app| {
        let _ = window.draw(app);
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&state), cx);
            this.auth_prompt_username_input
                .update(cx, |input, cx| input.set_text("alice", cx));
            this.auth_prompt_secret_input
                .update(cx, |input, cx| input.set_text("token-123", cx));
            this.try_auth_prompt_submit(cx);
        });
    });

    wait_until(
        "auth prompt should be cleared after successful submit with credentials",
        || store_for_assert.snapshot().auth_prompt.is_none(),
    );
}

#[gpui::test]
fn outdated_git_shows_one_sticky_update_notice(cx: &mut gpui::TestAppContext) {
    crate::view::git_version_notice::reset_outdated_git_notice_for_test();
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let with_git = |version_output: &str| {
        Arc::new(AppState {
            git_runtime: GitRuntimeState {
                preference: GitExecutablePreference::SystemPath,
                availability: GitExecutableAvailability::Available {
                    version_output: version_output.to_string(),
                },
            },
            ..AppState::test_default()
        })
    };

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(with_git("git version 2.45.1.windows.1"), cx);
            this.apply_state_snapshot(with_git("git version 2.55.0"), cx);
            // Back to the same old git (another window, a re-probe): no repeat.
            this.apply_state_snapshot(with_git("git version 2.45.1.windows.1"), cx);
        });
        let _ = window.draw(app);
    });

    let notices = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .toasts_for_tests(app)
            .into_iter()
            .filter(|(_, message)| message.contains("older than 2.53"))
            .collect::<Vec<_>>()
    });
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].0, components::ToastKind::Warning);
    assert!(notices[0].1.starts_with("Git 2.45 is older"), "{notices:?}");
}

#[gpui::test]
fn a_native_crash_report_action_is_available_without_an_issue_url_or_repository(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::{Extension, ExtensionId, Registrar, Registry};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Reporting(Rc<Cell<usize>>);
    impl Extension for Reporting {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.reporting").unwrap()
        }
        fn register(&self, registrar: &mut Registrar) {
            let opened = self.0.clone();
            registrar.crash_report_action(
                "report",
                Rc::new(move |host, _, cx| {
                    assert!(host.active_repository(cx).unwrap().is_none());
                    opened.set(opened.get() + 1);
                }),
            );
        }
    }
    let opened = Rc::new(Cell::new(0));
    cx.update(|app| {
        let registry = Registry::build(vec![Box::new(Reporting(opened.clone()))]).unwrap();
        extension_host::install(registry, app);
    });
    let report_dir = tempfile::tempdir().unwrap();
    let crash_log_path = report_dir.path().join("pending-startup-report.log");
    std::fs::write(&crash_log_path, "private raw crash text").unwrap();
    let snapshot = gitcomet_extension_api::StartupExitReport::new(
        crash_log_path.clone(),
        b"private raw crash text",
        gitcomet_extension_api::StartupExitReason::X11EventLoopError,
    );
    cx.update(|cx| {
        gitcomet_ui_kit::globals::set(cx, gitcomet_extension_api::host::RecoveredExit(snapshot))
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut config = GitCometViewConfig::normal(Some(StartupCrashReport {
        issue_url: String::new(),
        summary: "Previous process stopped".into(),
        crash_log_path: crash_log_path.clone(),
    }));
    config.workspace = WorkspaceBootstrap::Empty;
    let (view, cx) = cx.add_window_view(|window, cx| {
        GitCometView::new_with_config(store, events, config, window, cx)
    });
    test_support::redraw(cx);
    let button = cx
        .debug_bounds("startup_crash_report_open")
        .expect("Report Issue is visible");
    assert_eq!(opened.get(), 0, "rendering sends nothing");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(opened.get(), 1);
    assert!(crash_log_path.exists(), "review must preserve the report");
    view.read_with(cx, |view, _| assert!(view.startup_crash_report.is_some()));
    cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let reviewed = host.startup_exit_report(app).unwrap();
        assert_eq!(
            reviewed.reason(),
            gitcomet_extension_api::StartupExitReason::X11EventLoopError
        );
        reviewed.acknowledge().unwrap();
        host.refresh_startup_exit_report(app);
        assert!(host.startup_exit_report(app).is_none());
    });
    test_support::redraw(cx);
    assert!(cx.debug_bounds("startup_crash_report").is_none());
    assert!(!crash_log_path.exists());
}

#[gpui::test]
fn explicit_crash_dismissal_retries_private_cleanup_before_acknowledging(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::{CrashReportDismiss, Extension, ExtensionId, Registrar, Registry};
    use std::rc::Rc;

    struct Reporting(CrashReportDismiss);
    impl Extension for Reporting {
        fn id(&self) -> ExtensionId {
            ExtensionId::new("com.example.reporting").unwrap()
        }
        fn register(&self, registrar: &mut Registrar) {
            registrar.crash_report_action_with_dismiss(
                "report",
                Rc::new(|_, _, _| {}),
                self.0.clone(),
            );
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pending-startup-report.log");
    std::fs::write(&path, b"saved exit").unwrap();
    let private = dir.path().join("private-evidence");
    let token = gitcomet_core::startup_exit::current_session_token();
    let capture = gitcomet_core::startup_exit::PanicCaptureId::new_v4();
    let snapshot = gitcomet_extension_api::StartupExitReport::new_with_session(
        path.clone(),
        b"saved exit",
        gitcomet_extension_api::StartupExitReason::RustPanic,
        Some(token),
    )
    .with_panic_capture_id(capture);
    let cleanup_path = private.clone();
    let cleanup: CrashReportDismiss = Arc::new(move |received, received_capture| {
        assert_eq!(received, token);
        assert_eq!(received_capture, capture);
        std::fs::remove_file(&cleanup_path)
    });
    cx.update(|app| {
        extension_host::install(
            Registry::build(vec![Box::new(Reporting(cleanup))]).unwrap(),
            app,
        );
        gitcomet_ui_kit::globals::set(app, gitcomet_extension_api::host::RecoveredExit(snapshot));
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let config = GitCometViewConfig::normal(Some(StartupCrashReport {
        issue_url: String::new(),
        summary: "Unexpected exit".into(),
        crash_log_path: path.clone(),
    }));
    let (view, cx) = cx.add_window_view(|window, cx| {
        GitCometView::new_with_config(store, events, config, window, cx)
    });
    cx.update(|_, app| view.update(app, |this, cx| this.ignore_startup_crash_report(cx)));
    cx.run_until_parked();
    assert!(path.exists());
    view.read_with(cx, |view, _| assert!(view.startup_crash_report.is_some()));
    std::fs::write(&private, b"private capture").unwrap();
    cx.update(|_, app| view.update(app, |this, cx| this.ignore_startup_crash_report(cx)));
    cx.run_until_parked();
    assert!(!path.exists());
    assert!(!private.exists());
    view.read_with(cx, |view, _| assert!(view.startup_crash_report.is_none()));
}

#[gpui::test]
fn auth_prompt_is_a_toast_that_stays_until_answered(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::Passphrase,
        output: Some("Enter passphrase for key '/home/me/.ssh/id_ed25519':".to_string()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "git@example.com:repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    let state = Arc::new(state);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&state), cx)
        });
        let _ = window.draw(app);
    });

    let prompt_bounds = cx
        .debug_bounds("auth_prompt_toast")
        .expect("the passphrase prompt is a toast");
    let stack_bounds = cx
        .debug_bounds("toast_stack")
        .expect("the prompt sits in the toast stack");
    assert!(stack_bounds.contains(&prompt_bounds.center()));
    cx.update(|_window, app| {
        let prompts = view.read(app).toast_host.read(app).prompts_for_tests().to_vec();
        assert!(
            matches!(prompts.as_slice(), [toast_host::PromptToast::Auth(prompt)] if prompt.title == "Passphrase required"),
            "{prompts:?}"
        );
    });

    // Unlike other toasts it never times out.
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("auth_prompt_confirm").is_some());

    let cleared = Arc::new(AppState::test_default());
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.apply_state_snapshot(Arc::clone(&cleared), cx)
        });
        let _ = window.draw(app);
    });
    assert!(cx.debug_bounds("auth_prompt_toast").is_none());
    cx.update(|_window, app| {
        assert!(
            view.read(app)
                .toast_host
                .read(app)
                .prompts_for_tests()
                .is_empty()
        );
    });
}

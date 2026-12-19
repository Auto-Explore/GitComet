use super::*;

/// Card and Activity buttons dispatch to the store worker, which reduces on its
/// own thread. Syncing before it publishes pushes the stale snapshot back (the
/// slow macOS x64 runner lost that race).
fn sync_store_when(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    description: &str,
    reduced: impl Fn(&AppState) -> bool,
) {
    wait_until(cx, description, |cx| {
        cx.update(|_window, app| reduced(&view.read(app).store.snapshot()))
    });
    sync_store_snapshot(cx, view);
}

fn running_hook_activity(operation_id: u64) -> GitHookOperation {
    let output = (0..80)
        .map(|line| format!("checking file {line:02}\n"))
        .collect::<String>();
    GitHookOperation {
        id: GitOperationId(operation_id),
        label: "Commit".to_string(),
        context: Some("Exercise hook reporting".to_string()),
        time: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(operation_id),
        duration: None,
        status: GitHookOperationStatus::Running,
        handled_by_prompt: false,
        hooks: vec![gitcomet_state::model::GitHookRun {
            id: gitcomet_core::git_operation::HookExecutionId {
                sid: Arc::from("ui-test"),
                child_id: 1,
            },
            name: "pre-commit".to_string(),
            status: GitHookRunStatus::Running,
            exit_code: None,
            duration: None,
        }],
        output: Arc::new(std::collections::VecDeque::from([
            gitcomet_state::model::GitHookOutputChunk {
                stream: gitcomet_core::git_operation::GitOutputStream::Stderr,
                text: Arc::from(output.clone()),
            },
        ])),
        output_bytes: output.len(),
        output_truncated: false,
        latest_line: "checking file 79".to_string(),
        command: None,
        command_started: false,
        transfer: None,
        progress_lane: false,
        progress: None,
    }
}

fn hook_activity_state_for_two_repos(
    active_repo: RepoId,
    first: RepoState,
    second: RepoState,
) -> Arc<AppState> {
    Arc::new(AppState {
        repos: vec![first, second],
        active_repo: Some(active_repo),
        ..AppState::test_default()
    })
}

#[gpui::test]
fn silent_annex_command_exposes_stop_without_hooks_or_progress(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(730);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("annex-silent"),
        &CommitId("730".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let mut operation = running_hook_activity(730);
    operation.hooks.clear();
    operation.output = Default::default();
    operation.output_bytes = 0;
    operation.latest_line.clear();
    operation.label = "annex sync".into();
    operation.command_started = true;
    repo.feedback_mut().hook_activity = vec![operation];
    repo.feedback_mut().hook_activity_rev += 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    let stop = cx
        .debug_bounds("hook_activity_stop_730")
        .expect("silent annex command exposes Stop");
    cx.simulate_click(stop.center(), Modifiers::default());
    sync_store_snapshot(cx, &view);
    assert_eq!(
        cx.update(|_, app| view.read(app).state.repos[0].feedback.hook_activity[0].status),
        GitHookOperationStatus::Cancelling
    );
}

#[gpui::test]
fn lfs_transfer_without_hooks_opens_activity_and_shows_progress(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(729);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("lfs-transfer"),
        &CommitId("729".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let mut operation = running_hook_activity(729);
    operation.hooks.clear();
    operation.label = "LFS fetch".into();
    operation.transfer = Some(gitcomet_core::git_operation::TransferProgress {
        direction: "download".into(),
        files_done: 1,
        files_total: 2,
        bytes_done: 1_000_000,
        bytes_total: 8_000_000,
        name: "a.bin".into(),
    });
    operation.latest_line = operation.transfer.as_ref().unwrap().summary();
    repo.feedback_mut().hook_activity = vec![operation];
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_some(),
        "transfers should open activity without a hook"
    );
    let input = activity_text(cx, &view, "detail_729_transfer");
    assert_eq!(
        cx.update(|_, app| input.read(app).text().to_string()),
        "LFS download 1/2 files · 1 MB of 8 MB"
    );
}

fn activity_text(
    cx: &mut gpui::VisualTestContext,
    view: &Entity<GitCometView>,
    key: &str,
) -> Entity<components::TextInput> {
    cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .hook_activity_text_for_test(key)
    })
}

fn drag_activity_text(cx: &mut gpui::VisualTestContext, key: &'static str) {
    let bounds = cx.debug_bounds(key).expect("selectable text bounds");
    assert!(
        bounds.size.width > px(2.0) && bounds.size.height > px(0.0),
        "{key}: {bounds:?}"
    );
    let start = point(bounds.left() + px(1.0), bounds.center().y);
    let end = point(bounds.right() - px(1.0), bounds.center().y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn hook_activity_text_selects_copies_and_keeps_run_clicks(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let repo_id = RepoId(720);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("hook-selection"),
        &CommitId("720".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let mut older = running_hook_activity(720);
    older.status = GitHookOperationStatus::Succeeded;
    older.duration = Some(Duration::from_secs(2));
    let mut latest = running_hook_activity(721);
    latest.context = Some("Check café and 日本語".into());
    latest.duration = Some(Duration::from_secs(1));
    latest.hooks[0].duration = Some(Duration::from_millis(50));
    repo.feedback_mut().hook_activity = vec![older, latest];
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);

    for key in [
        "hook_activity_text_title",
        "hook_activity_text_repository",
        "hook_activity_text_runs_heading",
        "hook_activity_text_run_721_label",
        "hook_activity_text_run_721_status",
        "hook_activity_text_run_721_timestamp",
        "hook_activity_text_detail_721_label",
        "hook_activity_text_detail_721_status",
        "hook_activity_text_detail_721_duration",
        "hook_activity_text_detail_721_context",
        "hook_activity_text_hook_721_ui-test_1_name",
        "hook_activity_text_hook_721_ui-test_1_status",
        "hook_activity_text_hook_721_ui-test_1_duration",
        "hook_activity_text_output_heading",
    ] {
        let input = activity_text(cx, &view, key.strip_prefix("hook_activity_text_").unwrap());
        let original = cx.update(|_, app| input.read(app).text().to_string());
        drag_activity_text(cx, key);
        let selected = cx.update(|_, app| input.read(app).selected_text());
        assert!(
            selected.as_ref().is_some_and(|text| !text.is_empty()),
            "mouse selection in {key}"
        );
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            selected,
            "copy {key}"
        );
        cx.simulate_keystrokes("x backspace");
        assert_eq!(
            cx.update(|_, app| input.read(app).text().to_string()),
            original,
            "{key} stays read-only"
        );
    }

    // Dragging a different run's label must not navigate or transfer the release.
    drag_activity_text(cx, "hook_activity_text_run_720_label");
    assert!(
        cx.debug_bounds("hook_activity_text_detail_721_context")
            .is_some()
    );
    let bounds = cx.debug_bounds("hook_activity_text_run_720_label").unwrap();
    cx.simulate_click(bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_text_detail_720_context")
            .is_some(),
        "plain text click chooses the run"
    );

    let start = cx
        .debug_bounds("hook_activity_text_detail_720_context")
        .unwrap()
        .center();
    let end = cx.debug_bounds("hook_activity_close").unwrap().center();
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_some(),
        "selection release must not close the dialog"
    );
    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "Escape still minimizes from a focused text field"
    );
    assert!(cx.update(|_, app| {
        view.read(app)
            .minimized_hook_activity_repos
            .contains(&repo_id)
    }));
}

#[gpui::test]
fn hook_activity_live_output_preserves_selection_and_view(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));
    let repo_id = RepoId(722);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("hook-stream"),
        &CommitId("722".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    repo.feedback_mut()
        .hook_activity
        .push(running_hook_activity(722));
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);
    let input = activity_text(cx, &view, "output_722");
    let viewport = cx.debug_bounds("hook_activity_output_scroll").unwrap();
    let start = point(viewport.left() + px(15.0), viewport.top() + px(25.0));
    let end = point(viewport.left() + px(90.0), viewport.top() + px(65.0));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    draw_and_drain_test_window(cx);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw_and_drain_test_window(cx);
    let selected = cx.update(|_, app| {
        input
            .read(app)
            .selected_text()
            .expect("output drag selection")
    });
    assert!(selected.contains('\n'), "output selection spans lines");
    let offset = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .hook_activity_output_offset_for_test()
    });
    let more = "new café output\n".repeat(10);
    Arc::make_mut(&mut repo.feedback_mut().hook_activity[0].output).push_back(
        gitcomet_state::model::GitHookOutputChunk {
            stream: gitcomet_core::git_operation::GitOutputStream::Stdout,
            text: Arc::from(more.as_str()),
        },
    );
    repo.feedback_mut().hook_activity[0].output_bytes += more.len();
    repo.feedback_mut().hook_activity_rev += 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);
    assert_eq!(
        activity_text(cx, &view, "output_722"),
        input,
        "streaming reuses the entity"
    );
    assert_eq!(
        cx.update(|_, app| input.read(app).selected_text()),
        Some(selected.clone())
    );
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .hook_activity_output_offset_for_test()),
        offset
    );
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(selected)
    );
    let copy = cx
        .debug_bounds("hook_activity_copy_722")
        .expect("copy output button");
    cx.simulate_click(copy.center(), Modifiers::default());
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(repo.feedback.hook_activity[0].combined_output())
    );
    cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(toasts.contains(&(
            components::ToastKind::Success,
            "Git output copied to clipboard".into()
        )));
    });

    cx.update(|window, app| {
        input.update(app, |input, cx| {
            input.set_selected_range(0..5, false, window, cx)
        })
    });
    repo.feedback_mut().hook_activity[0].output = Arc::new(std::collections::VecDeque::from([
        gitcomet_state::model::GitHookOutputChunk {
            stream: gitcomet_core::git_operation::GitOutputStream::Stdout,
            text: Arc::from("retained output\n"),
        },
    ]));
    repo.feedback_mut().hook_activity[0].output_truncated = true;
    repo.feedback_mut().hook_activity_rev += 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    assert!(cx.update(|_, app| input.read(app).selected_range().is_empty()));
    assert!(
        cx.debug_bounds("hook_activity_text_output_truncation")
            .is_some()
    );

    let minimize = cx.debug_bounds("hook_activity_minimize").unwrap();
    cx.simulate_click(minimize.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let open = cx.debug_bounds("bottom_hook_activity").unwrap();
    cx.simulate_click(open.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.update(|_, app| activity_text_input_is_empty_selection(&view, app, "output_722")));
}

fn activity_text_input_is_empty_selection(
    view: &Entity<GitCometView>,
    app: &App,
    key: &str,
) -> bool {
    view.read(app)
        .popover_host
        .read(app)
        .hook_activity_text_for_test(key)
        .read(app)
        .selected_range()
        .is_empty()
}

#[gpui::test]
fn hook_activity_minimized_indicator_is_repository_specific(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let first = shortcut_fixture_repo(
        RepoId(723),
        &std::env::temp_dir().join("hook-first"),
        &CommitId("723".into()),
    );
    let second = shortcut_fixture_repo(
        RepoId(724),
        &std::env::temp_dir().join("hook-second"),
        &CommitId("724".into()),
    );
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first.id, first.clone(), second.clone()),
    );
    let idle = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
    let open = cx.debug_bounds("bottom_hook_activity").unwrap();
    cx.simulate_click(open.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("hook_activity_text_empty").is_some());
    drag_activity_text(cx, "hook_activity_text_empty");
    let empty_message = activity_text(cx, &view, "empty");
    let selection = cx.update(|_, app| empty_message.read(app).selected_text());
    assert!(selection.is_some());
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first.id, first.clone(), second.clone()),
    );
    assert_eq!(activity_text(cx, &view, "empty"), empty_message);
    assert_eq!(
        cx.update(|_, app| empty_message.read(app).selected_text()),
        selection
    );
    let minimize = cx.debug_bounds("hook_activity_minimize").unwrap();
    cx.simulate_click(minimize.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let selected = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
    assert_ne!(selected, idle);
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(second.id, first.clone(), second.clone()),
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        idle
    );
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first.id, first.clone(), second.clone()),
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        selected
    );
    apply_state(cx, &view, app_state_with_active_repo(second.clone()));
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first.id, first, second),
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        idle,
        "closing the repo forgets its session setting"
    );
}

#[gpui::test]
fn hook_activity_text_layout_and_selected_fill_across_appearances(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut repo = shortcut_fixture_repo(
        RepoId(725),
        &std::env::temp_dir().join("hook-appearance"),
        &CommitId("725".into()),
    );
    let mut operation = running_hook_activity(725);
    operation.label = "Pull".into();
    operation.context = Some("origin/main → main".into());
    operation.duration = Some(Duration::from_millis(3400));
    operation.status = GitHookOperationStatus::Succeeded;
    operation.hooks[0].name = "reference-transaction".into();
    operation.hooks[0].status = GitHookRunStatus::Succeeded;
    operation.hooks[0].duration = Some(Duration::from_millis(207));
    repo.feedback_mut().hook_activity.push(operation);
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        for density in [
            crate::appearance::UiDensity::Compact,
            crate::appearance::UiDensity::Comfortable,
        ] {
            cx.update(|_, app| {
                gitcomet_ui_kit::globals::set(
                    app,
                    crate::appearance::Appearance {
                        density,
                        ..Default::default()
                    },
                );
                view.update(app, |view, cx| view.set_theme(theme, cx));
            });
            draw_and_drain_test_window(cx);
            let idle = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
            let open = cx.debug_bounds("bottom_hook_activity").unwrap();
            cx.simulate_click(open.center(), Modifiers::default());
            draw_and_drain_test_window(cx);
            let panel = cx.debug_bounds("hook_activity_panel").unwrap();
            for key in [
                "title",
                "repository",
                "runs_heading",
                "run_725_label",
                "run_725_status",
                "run_725_timestamp",
                "detail_725_label",
                "detail_725_status",
                "detail_725_duration",
                "detail_725_context",
                "hook_725_ui-test_1_name",
                "hook_725_ui-test_1_status",
                "hook_725_ui-test_1_duration",
                "output_heading",
            ] {
                let input = activity_text(cx, &view, key);
                cx.update(|_, app| {
                    let input = input.read(app);
                    assert_eq!(
                        input.debug_displayed_single_line(),
                        Some(input.text()),
                        "{key} must show its full text when it fits ({density:?})"
                    );
                });
            }
            for selector in [
                "hook_activity_text_title",
                "hook_activity_text_repository",
                "hook_activity_text_detail_725_context",
                "hook_activity_text_hook_725_ui-test_1_name",
            ] {
                let text = cx.debug_bounds(selector).unwrap();
                assert!(
                    text.size.width > px(0.0) && text.size.height > px(0.0),
                    "{selector} has visible text"
                );
                assert!(
                    text.left() >= panel.left() && text.right() <= panel.right(),
                    "{selector} fits the dialog"
                );
                assert!(text.top() >= panel.top() && text.bottom() <= panel.bottom());
            }
            let minimize = cx.debug_bounds("hook_activity_minimize").unwrap();
            cx.simulate_click(minimize.center(), Modifiers::default());
            draw_and_drain_test_window(cx);
            let selected = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
            assert_ne!(
                selected, idle,
                "selected fill differs in each theme and density"
            );
            cx.simulate_mouse_move(open.center(), None, Modifiers::default());
            draw_and_drain_test_window(cx);
            assert_eq!(
                crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
                selected,
                "hover keeps selected fill"
            );
            cx.simulate_click(open.center(), Modifiers::default());
            draw_and_drain_test_window(cx);
            let close = cx.debug_bounds("hook_activity_close").unwrap();
            cx.simulate_click(close.center(), Modifiers::default());
            draw_and_drain_test_window(cx);
            assert_eq!(
                crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
                idle
            );
        }
    }
}

#[gpui::test]
fn hook_activity_dialog_only_hides_progress_for_its_own_repository(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let first_id = RepoId(718);
    let second_id = RepoId(719);
    let first_commit = CommitId("7187187187187187".into());
    let second_commit = CommitId("7197197197197197".into());
    let temp = std::env::temp_dir();
    let mut first = shortcut_fixture_repo(
        first_id,
        &temp.join(format!(
            "gitcomet_ui_test_{}_hook_repo_a",
            std::process::id()
        )),
        &first_commit,
    );
    let mut second = shortcut_fixture_repo(
        second_id,
        &temp.join(format!(
            "gitcomet_ui_test_{}_hook_repo_b",
            std::process::id()
        )),
        &second_commit,
    );

    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first.clone(), second.clone()),
    );
    first
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(718));
    first.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first.clone(), second.clone()),
    );
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_some(),
        "the first repository's running hook should open Activity"
    );

    second
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(719));
    second.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first, second),
    );
    draw_and_drain_test_window(cx);

    assert!(
        cx.debug_bounds("hook_progress_toast").is_some(),
        "Activity for one repository must not hide another repository's running hooks"
    );

    let open = cx
        .debug_bounds("hook_progress_open")
        .expect("expected the second repository's compact progress Open action");
    cx.simulate_click(open.center(), Modifiers::default());
    draw_and_drain_test_window(cx);

    assert!(
        cx.debug_bounds("hook_activity_repository_719").is_some(),
        "Activity opened from another repository's toast must identify that repository in its header"
    );
    assert!(
        cx.debug_bounds("hook_activity_repository_718").is_none(),
        "the header must not keep identifying the active repository after a cross-repository toast is opened"
    );
}

#[gpui::test]
fn hook_activity_dialog_only_suppresses_completion_for_its_own_repository(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let first_id = RepoId(720);
    let second_id = RepoId(721);
    let first_commit = CommitId("7207207207207207".into());
    let second_commit = CommitId("7217217217217217".into());
    let temp = std::env::temp_dir();
    let mut first = shortcut_fixture_repo(
        first_id,
        &temp.join(format!(
            "gitcomet_ui_test_{}_notice_repo_a",
            std::process::id()
        )),
        &first_commit,
    );
    let mut second = shortcut_fixture_repo(
        second_id,
        &temp.join(format!(
            "gitcomet_ui_test_{}_notice_repo_b",
            std::process::id()
        )),
        &second_commit,
    );

    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first.clone(), second.clone()),
    );
    first
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(720));
    first.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first.clone(), second.clone()),
    );
    draw_and_drain_test_window(cx);

    second
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(721));
    second.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first.clone(), second.clone()),
    );
    second.feedback_mut().hook_activity[0].status = GitHookOperationStatus::Succeeded;
    second.feedback_mut().hook_activity[0].duration = Some(Duration::from_secs(1));
    second.feedback_mut().hook_activity[0].hooks[0].status = GitHookRunStatus::Succeeded;
    second.feedback_mut().hook_activity[0].hooks[0].duration = Some(Duration::from_secs(1));
    second.feedback_mut().hook_activity_rev = 2;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(first_id, first, second),
    );

    let second_repo_notices = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .hook_activity_notice_count_for_test(second_id)
    });
    assert_eq!(
        second_repo_notices, 1,
        "Activity for one repository must not suppress another repository's completion notice"
    );
}

#[gpui::test]
fn hook_activity_auto_opens_centered_and_minimizes_to_compact_progress(
    cx: &mut gpui::TestAppContext,
) {
    // Measures Compact layout; a fresh session now defaults to Comfortable.
    cx.update(crate::appearance::pin_compact_for_test);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(714);
    let commit_id = CommitId("7147147147147147".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_bottom_hook_activity",
        std::process::id()
    ));
    let repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);

    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let idle_button = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
    assert!(
        cx.debug_bounds("bottom_hook_activity_running").is_none(),
        "the idle Activity button must not show a running indicator"
    );
    assert!(
        cx.debug_bounds("bottom_hook_activity_lightning").is_some(),
        "the Activity button must always use the lightning-bolt icon"
    );
    let activity_bounds = cx
        .debug_bounds("bottom_hook_activity")
        .expect("expected Git hook Activity button");
    let zoom_bounds = cx
        .debug_bounds("bottom_status_bar_zoom")
        .expect("expected bottom status bar zoom button");
    assert!(
        activity_bounds.right() <= zoom_bounds.left(),
        "the Activity button must sit immediately before zoom"
    );

    let mut repo_with_hook = repo.clone();
    repo_with_hook
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(714));
    let hook_template = repo_with_hook.feedback.hook_activity[0].hooks[0].clone();
    repo_with_hook.feedback_mut().hook_activity[0]
        .hooks
        .extend((2..=18).map(|child_id| {
            let mut hook = hook_template.clone();
            hook.id.child_id = child_id;
            hook.name = if child_id % 2 == 0 {
                format!("post-index-change-{child_id:02}")
            } else {
                format!("pre-commit-{child_id:02}")
            };
            hook
        }));
    repo_with_hook.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("bottom_hook_activity_running").is_some(),
        "the cached bottom bar must repaint when a hook starts"
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_none(),
        "the compact hook toast must stay hidden while the Activity dialog is open"
    );

    let panel = cx
        .debug_bounds("hook_activity_panel")
        .expect("expected hook Activity to open automatically");
    let window_size = cx.update(|window, _app| window.window_bounds().get_bounds().size);
    let window_width: f32 = window_size.width.into();
    let window_height: f32 = window_size.height.into();
    let ui_scale_percent = cx.update(|_window, app| view.read(app).ui_scale_percent);
    let scaled = |value: f32| -> f32 {
        crate::ui_scale::design_px_from_percent(value, ui_scale_percent).into()
    };
    let panel_width: f32 = panel.size.width.into();
    let panel_height: f32 = panel.size.height.into();
    // The dialog opens at its floor and grows with the window, so pin the
    // bounds it must stay inside rather than one fixed size.
    let available_width = (window_width - scaled(32.0)).max(0.0);
    let available_height = (window_height - scaled(32.0)).max(0.0);
    assert!(
        panel_width <= available_width + 1.0
            && panel_width >= scaled(900.0).min(available_width) - 1.0,
        "expected the dialog width between its floor and the viewport          (actual={panel_width}, available={available_width})"
    );
    assert!(
        panel_height <= available_height + 1.0
            && panel_height >= scaled(680.0).min(available_height) - 1.0,
        "expected the dialog height between its floor and the viewport          (actual={panel_height}, available={available_height})"
    );
    let panel_center = panel.center();
    let panel_center_x: f32 = panel_center.x.into();
    let panel_center_y: f32 = panel_center.y.into();
    assert!(
        (panel_center_x - window_width / 2.0).abs() < 2.0
            && (panel_center_y - window_height / 2.0).abs() < 2.0,
        "expected hook Activity to be centered in the app window"
    );
    let history_rail = cx
        .debug_bounds("hook_activity_history_rail")
        .expect("expected compact run history rail");
    let detail = cx
        .debug_bounds("hook_activity_detail")
        .expect("expected hook run detail pane");
    assert!(
        detail.size.width > history_rail.size.width,
        "the output detail pane should receive more space than run history"
    );
    let run_row = cx
        .debug_bounds("hook_activity_run_714")
        .expect("expected active run in history");
    let run_row_height: f32 = run_row.size.height.into();
    let expected_row_height: f32 = cx.update(|_window, app| {
        crate::ui_scale::UiScale::current(app)
            .row_height(48.0, 56.0)
            .into()
    });
    assert!(
        (run_row_height - expected_row_height).abs() <= scaled(1.0),
        "run history should use two-line rows at the selected density (height={run_row_height})"
    );
    assert!(
        cx.debug_bounds("hook_activity_run_timestamp_714").is_some(),
        "the run history row should show its start timestamp"
    );
    assert!(
        cx.debug_bounds("hook_activity_operation_context").is_some(),
        "the selected run should show its operation context"
    );
    assert!(
        cx.debug_bounds("hook_activity_output_scrollbar").is_some(),
        "the output log must render a visible scrollbar"
    );
    assert!(
        cx.debug_bounds("hook_activity_hooks_scrollbar").is_some(),
        "the hook line list must render a visible scrollbar"
    );
    let main_area = cx
        .debug_bounds("hook_activity_main_area")
        .expect("expected hook Activity main area");
    let hooks_area = cx
        .debug_bounds("hook_activity_hooks_container")
        .expect("expected scrollable hook line list");
    let output_area = cx
        .debug_bounds("hook_activity_output_container")
        .expect("expected output log area");
    let main_height: f32 = main_area.size.height.into();
    let hooks_height: f32 = hooks_area.size.height.into();
    let output_height: f32 = output_area.size.height.into();
    let section_gap: f32 = (output_area.top() - hooks_area.bottom()).into();
    assert!(
        hooks_height <= main_height * 0.34,
        "hook lines must use no more than one third of the main area (hooks={hooks_height}, main={main_height})"
    );
    assert!(
        output_height >= main_height * 0.66,
        "the output log must receive at least two thirds of the main area (output={output_height}, main={main_height})"
    );
    assert!(
        section_gap >= scaled(7.0),
        "the hook lines and terminal output should have visible breathing room (gap={section_gap})"
    );
    assert!(
        cx.debug_bounds("hook_activity_output_terminal_header")
            .is_some(),
        "the output log should render terminal-style chrome"
    );

    let hooks_are_near_bottom = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .hook_activity_hooks_are_near_bottom_for_test()
        })
    };
    assert!(
        hooks_are_near_bottom(cx),
        "the hook line list should initially follow the newest hook"
    );
    cx.update(|_window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| {
            host.scroll_hook_activity_hooks_to_top_for_test(cx)
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        !hooks_are_near_bottom(cx),
        "the hook line list must remain manually scrollable"
    );

    let minimize = cx
        .debug_bounds("hook_activity_minimize")
        .expect("expected hook Activity minimize button");
    cx.simulate_mouse_move(minimize.center(), None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        Some("Minimize to a toast and keep future hook activity minimized".into())
    );
    let close = cx
        .debug_bounds("hook_activity_close")
        .expect("expected hook Activity close button beside minimize");
    cx.simulate_mouse_move(close.center(), None, Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        Some("Close and automatically reopen when new hook activity starts".into())
    );

    let output_is_near_bottom = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .hook_activity_output_is_near_bottom_for_test()
        })
    };
    assert!(
        output_is_near_bottom(cx),
        "the output log should initially stick to its newest output"
    );

    cx.update(|_window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| {
            host.scroll_hook_activity_output_to_top_for_test(cx)
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        !output_is_near_bottom(cx),
        "scrolling up should pause automatic output following"
    );
    let additional_output = "one more check completed\n";
    Arc::make_mut(&mut repo_with_hook.feedback_mut().hook_activity[0].output).push_back(
        gitcomet_state::model::GitHookOutputChunk {
            stream: gitcomet_core::git_operation::GitOutputStream::Stdout,
            text: Arc::from(additional_output),
        },
    );
    repo_with_hook.feedback_mut().hook_activity[0].output_bytes += additional_output.len();
    repo_with_hook.feedback_mut().hook_activity[0].latest_line =
        "one more check completed".to_string();
    repo_with_hook.feedback_mut().hook_activity_rev = 2;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    assert!(
        !output_is_near_bottom(cx),
        "new output must not pull a user away from an earlier log section"
    );

    cx.update(|_window, app| {
        let popover_host = view.read(app).popover_host.clone();
        popover_host.update(app, |host, cx| {
            host.scroll_hook_activity_output_to_bottom_for_test(cx)
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        output_is_near_bottom(cx),
        "reaching the bottom should resume output following"
    );

    let stop = cx
        .debug_bounds("hook_activity_stop_714")
        .expect("expected danger-colored Stop button for the active operation");
    cx.simulate_click(stop.center(), Modifiers::default());
    sync_store_when(cx, &view, "the store to cancel the operation", |state| {
        state.repos.iter().any(|repo| {
            repo.feedback.hook_activity.iter().any(|operation| {
                operation.id.0 == 714 && operation.status == GitHookOperationStatus::Cancelling
            })
        })
    });
    assert!(
        cx.debug_bounds("hook_activity_panel").is_some(),
        "Stop should keep Activity open instead of replacing it with a confirmation dialog"
    );
    let status_after_stop = cx.update(|_window, app| {
        view.read(app)
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| {
                repo.feedback
                    .hook_activity
                    .iter()
                    .find(|operation| operation.id.0 == 714)
            })
            .map(|operation| operation.status)
    });
    assert_eq!(
        status_after_stop,
        Some(GitHookOperationStatus::Cancelling),
        "Stop should request cancellation immediately"
    );

    let minimize = cx
        .debug_bounds("hook_activity_minimize")
        .expect("expected hook Activity minimize button");
    cx.simulate_click(minimize.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "minimizing should close the Activity dialog"
    );
    let minimized_button = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");
    assert_ne!(
        minimized_button, idle_button,
        "minimizing must immediately highlight the cached button"
    );
    let compact_toast = cx
        .debug_bounds("hook_progress_toast")
        .expect("minimizing an active run should reveal compact progress");
    let compact_width: f32 = compact_toast.size.width.into();
    assert!(
        (compact_width - scaled(300.0)).abs() < 1.0,
        "the minimized hook progress toast must have a fixed 300px width (actual={compact_width})"
    );

    repo_with_hook.feedback_mut().hook_activity_rev = 3;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "updates in the same Git operation chain must remain minimized"
    );

    repo_with_hook.feedback_mut().hook_activity[0].status = GitHookOperationStatus::Succeeded;
    repo_with_hook.feedback_mut().hook_activity[0].duration = Some(Duration::from_secs(1));
    repo_with_hook.feedback_mut().hook_activity[0].hooks[0].status = GitHookRunStatus::Succeeded;
    repo_with_hook.feedback_mut().hook_activity[0].hooks[0].duration = Some(Duration::from_secs(1));
    repo_with_hook.feedback_mut().hook_activity_rev = 4;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_none(),
        "compact hook progress should disappear when the minimized run finishes"
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        minimized_button
    );

    repo_with_hook
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(715));
    repo_with_hook.feedback_mut().hook_activity_rev = 5;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "explicit minimization must persist across separate Git operations"
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_some(),
        "future operations should remain represented by the compact toast"
    );

    let open = cx
        .debug_bounds("hook_progress_open")
        .expect("expected compact progress Open action");
    cx.simulate_click(open.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_progress_toast").is_none(),
        "opening Activity from compact progress must hide the toast"
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        minimized_button
    );
    let selected = cx
        .debug_bounds("hook_activity_selected_run")
        .expect("expected selected latest run");
    let run_715 = cx
        .debug_bounds("hook_activity_run_715")
        .expect("expected newest run");
    assert!(
        run_715.contains(&selected.center()),
        "opening Activity should select the latest run by default"
    );

    let close = cx
        .debug_bounds("hook_activity_close")
        .expect("expected X button while a hook is active");
    cx.simulate_click(close.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "X should close the Activity dialog"
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        idle_button
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_some(),
        "the active hook should return to compact progress after X closes Activity"
    );

    repo_with_hook.feedback_mut().hook_activity[1].status = GitHookOperationStatus::Succeeded;
    repo_with_hook.feedback_mut().hook_activity[1].duration = Some(Duration::from_secs(1));
    repo_with_hook.feedback_mut().hook_activity[1].hooks[0].status = GitHookRunStatus::Succeeded;
    repo_with_hook.feedback_mut().hook_activity[1].hooks[0].duration = Some(Duration::from_secs(1));
    repo_with_hook
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(716));
    repo_with_hook.feedback_mut().hook_activity_rev = 6;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    draw_and_drain_test_window(cx);
    let selected = cx
        .debug_bounds("hook_activity_selected_run")
        .expect("expected selected run marker after X restored auto-open");
    let run_716 = cx
        .debug_bounds("hook_activity_run_716")
        .expect("expected newly auto-opened run");
    assert!(
        run_716.contains(&selected.center()),
        "closing with X should make the next hook activity auto-open and select its run"
    );

    repo_with_hook
        .feedback_mut()
        .hook_activity
        .push(running_hook_activity(717));
    repo_with_hook.feedback_mut().hook_activity_rev = 7;
    apply_state(
        cx,
        &view,
        app_state_with_active_repo(repo_with_hook.clone()),
    );
    let selected = cx
        .debug_bounds("hook_activity_selected_run")
        .expect("expected selected run marker after another run starts");
    let run_716 = cx
        .debug_bounds("hook_activity_run_716")
        .expect("expected previously selected run");
    assert!(
        run_716.contains(&selected.center()),
        "a new run must not replace the user's current selection while Activity is open"
    );
}

#[gpui::test]
fn hook_activity_stays_minimized_when_another_overlay_blocks_auto_open(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(717);
    let commit_id = CommitId("7177177177177177".into());
    let workdir = std::env::temp_dir().join(format!(
        "gitcomet_ui_test_{}_hook_activity_blocked",
        std::process::id()
    ));
    let mut repo = shortcut_fixture_repo(repo_id, &workdir, &commit_id);
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let idle_button = crate::test_support::painted_control_quads(cx, "bottom_hook_activity");

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::ChangeTrackingSettings,
                    point(px(72.0), px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    draw_and_drain_test_window(cx);
    assert!(
        popover_is_open(cx, &view),
        "expected a pre-existing overlay before the hook starts"
    );

    repo.feedback_mut()
        .hook_activity
        .push(running_hook_activity(717));
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "hook Activity must not displace an overlay that is already open"
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_some(),
        "a blocked auto-open should fall back to compact progress"
    );

    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    assert!(
        !popover_is_open(cx, &view),
        "expected the blocking overlay to close"
    );

    repo.feedback_mut().hook_activity_rev = 2;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    assert!(
        cx.debug_bounds("hook_activity_panel").is_none(),
        "closing the blocking overlay must not auto-open the already-minimized chain later"
    );
    assert!(
        cx.debug_bounds("hook_progress_toast").is_some(),
        "compact progress should remain available after the blocking overlay closes"
    );
    assert_eq!(
        crate::test_support::painted_control_quads(cx, "bottom_hook_activity"),
        idle_button,
        "a blocked auto-open does not enable keep-minimized styling"
    );
}

fn running_fetch(operation_id: u64, percent: Option<u8>) -> GitHookOperation {
    GitHookOperation {
        id: GitOperationId(operation_id),
        label: "Fetch".to_string(),
        context: Some("All remotes".to_string()),
        time: std::time::SystemTime::UNIX_EPOCH,
        duration: None,
        status: GitHookOperationStatus::Running,
        handled_by_prompt: false,
        hooks: Vec::new(),
        output: Default::default(),
        output_bytes: 0,
        output_truncated: false,
        latest_line: String::new(),
        command: None,
        command_started: false,
        transfer: None,
        progress_lane: true,
        progress: percent.map(|percent| gitcomet_core::git_progress::GitProgressMeter {
            title: Arc::from("Receiving objects"),
            percent: Some(percent),
            estimated: false,
        }),
    }
}

#[gpui::test]
fn operation_progress_card_shows_git_meter_and_stops_the_operation(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(731);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_operation_progress",
            std::process::id()
        )),
        &CommitId("7317317317317317".into()),
    );
    repo.feedback_mut()
        .hook_activity
        .push(running_fetch(731, Some(45)));
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);

    assert!(cx.debug_bounds("operation_progress_toast_731").is_some());
    let lane = cx.update(|_window, app| {
        let host = view.read(app).toast_host.read(app);
        (
            host.operation_progress_for_tests().to_vec(),
            host.has_progress_ticker_for_tests(),
        )
    });
    assert_eq!(lane.0.len(), 1);
    assert_eq!(lane.0[0].percent_label().as_deref(), Some("45%"));
    assert!(!lane.1, "no ticker outside the live runtime");

    let stop = cx
        .debug_bounds("operation_progress_stop_731")
        .expect("Stop on the progress card");
    cx.simulate_click(stop.center(), Modifiers::default());
    sync_store_when(cx, &view, "the store to cancel the operation", |state| {
        state.repos[0]
            .feedback
            .hook_activity
            .first()
            .is_some_and(|operation| operation.status == GitHookOperationStatus::Cancelling)
    });
    let status = cx.update(|_window, app| {
        view.read(app).state.repos[0]
            .feedback
            .hook_activity
            .first()
            .map(|operation| operation.status)
    });
    assert_eq!(status, Some(GitHookOperationStatus::Cancelling));

    repo.feedback_mut().hook_activity.clear();
    repo.feedback_mut().hook_activity_rev = 2;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("operation_progress_toast_731").is_none());
}

#[gpui::test]
fn pull_monitor_opens_exact_command_details_and_can_stop_while_silent(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(751);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("pull-monitor"),
        &CommitId("751".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let command = "git -C '/work/repository with spaces' pull --progress --rebase --no-prune -- origin refs/heads/feature/long-upstream-branch-name";
    let mut pull = running_fetch(751, None);
    pull.label = "Pull".into();
    pull.context = Some("origin/feature → topic · rebase".into());
    pull.time = std::time::SystemTime::now();
    pull.command = Some(Arc::from(command));
    let mut newer = pull.clone();
    newer.id = GitOperationId(752);
    newer.status = GitHookOperationStatus::Succeeded;
    newer.command = Some(Arc::from("git pull --ff-only -- origin refs/heads/other"));
    repo.feedback_mut().hook_activity = vec![pull, newer];
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    assert!(cx.debug_bounds("operation_progress_toast_751").is_some());
    // A silent pull keeps the empty bar, so the card never grows when git reports.
    assert!(cx.debug_bounds("operation_progress_bar_751").is_some());
    assert!(cx.debug_bounds("hook_activity_panel").is_none());
    let details = cx
        .debug_bounds("operation_progress_details_751")
        .expect("Pull details");
    cx.simulate_click(details.center(), Modifiers::default());
    draw_and_drain_test_window(cx);

    assert!(cx.debug_bounds("hook_activity_command_751").is_some());
    assert!(cx.debug_bounds("hook_activity_command_752").is_none());
    assert!(cx.debug_bounds("hook_activity_hooks_container").is_none());
    assert!(cx.debug_bounds("operation_progress_toast_751").is_none());
    let input = activity_text(cx, &view, "command_751");
    assert_eq!(
        cx.update(|_, app| input.read(app).text().to_string()),
        command
    );
    let copy = cx.debug_bounds("hook_activity_copy_command_751").unwrap();
    cx.simulate_click(copy.center(), Modifiers::default());
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(command)
    );
    cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(toasts.contains(&(
            components::ToastKind::Success,
            "Command copied to clipboard".into()
        )));
    });

    let close = cx.debug_bounds("hook_activity_close").unwrap();
    cx.simulate_click(close.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("operation_progress_toast_751").is_some());
    let details = cx.debug_bounds("operation_progress_details_751").unwrap();
    cx.simulate_click(details.center(), Modifiers::default());
    draw_and_drain_test_window(cx);

    let stop = cx
        .debug_bounds("hook_activity_stop_751")
        .expect("Stop while Pull is silent");
    cx.simulate_click(stop.center(), Modifiers::default());
    sync_store_when(cx, &view, "Pull cancellation", |state| {
        state.repos[0].feedback.hook_activity[0].status == GitHookOperationStatus::Cancelling
    });
    assert_eq!(
        cx.update(|_, app| view.read(app).state.repos[0].feedback.hook_activity[1].status),
        GitHookOperationStatus::Succeeded
    );
}

#[gpui::test]
fn pull_keeps_a_direct_stop_control_when_another_repository_starts_hooks(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo_id = RepoId(753);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("pull-hook-monitor"),
        &CommitId("753".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let mut pull = running_hook_activity(753);
    pull.label = "Pull".into();
    pull.context = Some("origin/main → topic".into());
    pull.progress_lane = true;
    pull.command = Some(Arc::from(
        "git pull --rebase --no-prune -- origin refs/heads/main",
    ));
    repo.feedback_mut().hook_activity = vec![pull];
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);
    let minimize = cx
        .debug_bounds("hook_activity_minimize")
        .expect("hook activity opens");
    cx.simulate_click(minimize.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    let mut other = shortcut_fixture_repo(
        RepoId(754),
        &std::env::temp_dir().join("other-hook-monitor"),
        &CommitId("754".into()),
    );
    let mut other_pull = running_hook_activity(754);
    other_pull.label = "Pull".into();
    other_pull.context = Some("upstream/release → release".into());
    other_pull.progress_lane = true;
    other_pull.command = Some(Arc::from(
        "git pull --rebase --no-prune -- upstream refs/heads/release",
    ));
    other.feedback_mut().hook_activity = vec![other_pull];
    other.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(repo_id, repo, other),
    );
    draw_and_drain_test_window(cx);
    if let Some(minimize) = cx.debug_bounds("hook_activity_minimize") {
        cx.simulate_click(minimize.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
    }
    assert!(cx.debug_bounds("operation_progress_toast_753").is_some());
    assert!(cx.debug_bounds("operation_progress_toast_754").is_some());
    assert!(cx.debug_bounds("operation_progress_stop_754").is_some());
    let monitors = cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .operation_progress_for_tests()
            .to_vec()
    });
    assert_eq!(monitors.len(), 2);
    assert_eq!(
        monitors[0].subtitle,
        "pull-hook-monitor · origin/main → topic"
    );
    assert_eq!(
        monitors[1].subtitle,
        "other-hook-monitor · upstream/release → release"
    );
    assert_eq!(monitors[0].phase(), "Running pre-commit hook");
    assert_eq!(monitors[0].percent_label(), None);
    let stop = cx
        .debug_bounds("operation_progress_stop_753")
        .expect("each Pull retains its own Stop");
    cx.simulate_click(stop.center(), Modifiers::default());
    sync_store_when(cx, &view, "Pull hook cancellation", |state| {
        state.repos[0].feedback.hook_activity[0].status == GitHookOperationStatus::Cancelling
    });
    assert_eq!(
        cx.update(|_, app| view.read(app).state.repos[1].feedback.hook_activity[0].status),
        GitHookOperationStatus::Running
    );
}

#[gpui::test]
fn hook_runs_stay_out_of_the_operation_progress_lane(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(732);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_operation_progress_hooks",
            std::process::id()
        )),
        &CommitId("7327327327327327".into()),
    );
    let mut with_hook = running_hook_activity(732);
    with_hook.progress_lane = true;
    repo.feedback_mut().hook_activity.push(with_hook);
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);

    let lane_len = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .operation_progress_for_tests()
            .len()
    });
    assert_eq!(lane_len, 0);
    assert!(cx.debug_bounds("operation_progress_toast_732").is_none());
}

#[gpui::test]
fn maintenance_recommendation_stays_until_answered(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(741);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_maintenance_card",
            std::process::id()
        )),
        &CommitId("7417417417417417".into()),
    );
    repo.common_dir = Some(Arc::from(std::path::Path::new(
        "/tmp/maintenance-card/.git",
    )));
    repo.maintenance.recommended = true;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    for index in 0..3 {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.push_toast(components::ToastKind::Warning, format!("newer {index}"), cx);
            });
        });
    }
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("maintenance_recommendation_741").is_some(),
        "newer toasts must not push the question out of view"
    );

    let later = cx
        .debug_bounds("maintenance_later_741")
        .expect("Remind me later");
    cx.simulate_click(later.center(), Modifiers::default());
    sync_store_when(
        cx,
        &view,
        "the store to clear the recommendation",
        |state| !state.repos[0].maintenance.recommended,
    );
    draw_and_drain_test_window(cx);
    let recommended =
        cx.update(|_window, app| view.read(app).state.repos[0].maintenance.recommended);
    assert!(!recommended);
    assert!(cx.debug_bounds("maintenance_recommendation_741").is_none());

    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    let start = cx.debug_bounds("maintenance_start_741").expect("Start");
    cx.simulate_click(start.center(), Modifiers::default());
    sync_store_when(
        cx,
        &view,
        "the store to clear the recommendation",
        |state| !state.repos[0].maintenance.recommended,
    );
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("maintenance_recommendation_741").is_none());
}

#[test]
fn maintenance_progress_card_explains_the_wait() {
    let progress = super::super::operation_progress::OperationProgress {
        command: None,
        latest_line: String::new(),
        repo_id: RepoId(1),
        operation_id: GitOperationId(1),
        label: "Maintenance".to_string(),
        subtitle: "app · Repacking objects".to_string(),
        started: std::time::SystemTime::UNIX_EPOCH,
        cancelling: false,
        progress: Some(gitcomet_core::git_progress::GitProgressMeter::estimated(
            "Writing new pack",
            46,
        )),
    };
    assert_eq!(progress.title(), "Optimizing repository…");
    assert!(progress.explanation().is_some());
    assert_eq!(progress.percent_label().as_deref(), Some("~46%"));
}

#[gpui::test]
fn operation_progress_card_keeps_percentage_and_counts_steady(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(733);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_operation_progress_steady",
            std::process::id()
        )),
        &CommitId("7337337337337337".into()),
    );

    let now = std::time::SystemTime::now();
    let samples = [
        (
            5_u64,
            1_u8,
            "Receiving objects:   1% (9/947019), 980.00 KiB",
            false,
        ),
        (
            10_u64,
            1_u8,
            "Receiving objects:   1% (9/947019), 980.00 KiB | 980.00 KiB/s",
            true,
        ),
        (
            175_u64,
            90_u8,
            "Receiving objects:  90% (854840/947019), 1.13 GiB | 10.33 MiB/s",
            true,
        ),
        (
            185_u64,
            90_u8,
            "Receiving objects:  90% (859502/947019), 1.20 GiB | 8.66 MiB/s",
            true,
        ),
        (
            750_u64,
            100_u8,
            "Receiving objects: 100% (947019/947019), 1.35 GiB | 102.40 MiB/s, done.",
            true,
        ),
    ];

    let mut expected_toast_size = None;
    let mut expected_percent_bounds = None;
    let mut expected_elapsed_right = None;
    let mut expected_2m_elapsed_width = None;
    let mut expected_total_bounds = None;
    let mut expected_bytes_bounds = None;
    let mut expected_speed_bounds = None;

    for (rev, (elapsed_secs, percent, line, has_speed)) in samples.into_iter().enumerate() {
        let mut fetch = running_fetch(733, Some(percent));
        fetch.time = now - Duration::from_secs(elapsed_secs);
        fetch.latest_line = line.to_string();
        repo.feedback_mut().hook_activity = vec![fetch];
        repo.feedback_mut().hook_activity_rev = rev as u64 + 1;
        apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
        draw_and_drain_test_window(cx);

        let toast = cx
            .debug_bounds("operation_progress_toast_733")
            .expect("operation progress toast bounds");
        let percent_bounds = cx
            .debug_bounds("operation_progress_percent_733")
            .expect("operation progress percent bounds");
        let elapsed_bounds = cx
            .debug_bounds("operation_progress_elapsed_733")
            .expect("operation progress elapsed bounds");
        let total_bounds = cx
            .debug_bounds("operation_progress_total_733")
            .expect("operation progress total bounds");
        let bytes_bounds = cx
            .debug_bounds("operation_progress_bytes_733")
            .expect("operation progress bytes bounds");

        match expected_toast_size {
            None => {
                assert!(toast.size.width <= px(420.0), "{toast:?}");
                expected_toast_size = Some(toast.size);
            }
            Some(expected) => assert_eq!(toast.size, expected, "toast size at {line}"),
        }
        match expected_percent_bounds {
            None => expected_percent_bounds = Some(percent_bounds),
            Some(expected) => assert_eq!(
                (percent_bounds.origin, percent_bounds.size.width),
                (expected.origin, expected.size.width),
                "percent bounds shifted at {line}"
            ),
        }
        match expected_elapsed_right {
            None => expected_elapsed_right = Some(elapsed_bounds.right()),
            Some(expected) => assert_eq!(
                elapsed_bounds.right(),
                expected,
                "elapsed right edge shifted at {line}"
            ),
        }
        if matches!(elapsed_secs, 175 | 185) {
            match expected_2m_elapsed_width {
                None => expected_2m_elapsed_width = Some(elapsed_bounds.size.width),
                Some(expected) => assert_eq!(
                    elapsed_bounds.size.width, expected,
                    "2m/3m elapsed width shifted at {line}"
                ),
            }
        }
        match expected_total_bounds {
            None => expected_total_bounds = Some(total_bounds),
            Some(expected) => assert_eq!(
                (total_bounds.origin.x, total_bounds.size.width),
                (expected.origin.x, expected.size.width),
                "total count bounds shifted at {line}"
            ),
        }
        match expected_bytes_bounds {
            None => expected_bytes_bounds = Some(bytes_bounds),
            Some(expected) => assert_eq!(
                (
                    bytes_bounds.origin.x,
                    bytes_bounds.right(),
                    bytes_bounds.size.width,
                ),
                (expected.origin.x, expected.right(), expected.size.width),
                "bytes bounds shifted at {line}"
            ),
        }
        if has_speed {
            let speed_bounds = cx
                .debug_bounds("operation_progress_speed_733")
                .expect("operation progress speed bounds");
            assert!(speed_bounds.right() <= toast.right(), "{speed_bounds:?}");
            match expected_speed_bounds {
                None => expected_speed_bounds = Some(speed_bounds),
                Some(expected) => assert_eq!(
                    (
                        speed_bounds.origin.x,
                        speed_bounds.right(),
                        speed_bounds.size.width,
                    ),
                    (expected.origin.x, expected.right(), expected.size.width),
                    "speed bounds shifted at {line}"
                ),
            }
        }
    }

    let mut enum_right = None;
    let mut enum_height = None;
    for (rev, count) in [(10_u64, 12_u64), (11, 1200), (12, 947019)] {
        let mut fetch = running_fetch(733, None);
        fetch.time = now - Duration::from_secs(3);
        fetch.progress = Some(gitcomet_core::git_progress::GitProgressMeter {
            title: Arc::from("Enumerating objects"),
            percent: None,
            estimated: false,
        });
        fetch.latest_line = format!("remote: Enumerating objects: {count}");
        repo.feedback_mut().hook_activity = vec![fetch];
        repo.feedback_mut().hook_activity_rev = rev;
        apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
        draw_and_drain_test_window(cx);

        let toast = cx
            .debug_bounds("operation_progress_toast_733")
            .expect("enumerating toast bounds");
        let count_bounds = cx
            .debug_bounds("operation_progress_count_733")
            .expect("enumerating count bounds");
        assert!(cx.debug_bounds("operation_progress_percent_733").is_none());
        match enum_height {
            None => enum_height = Some(toast.size.height),
            Some(expected) => assert_eq!(toast.size.height, expected, "count={count}"),
        }
        match enum_right {
            None => enum_right = Some(count_bounds.right()),
            Some(expected) => assert_eq!(
                count_bounds.right(),
                expected,
                "enumerating count right edge shifted at {count}"
            ),
        }
    }

    let mut est_percent_bounds = None;
    for (rev, percent) in [(13_u64, 9_u8), (14, 46), (15, 100)] {
        let mut maint = running_fetch(733, Some(percent));
        maint.label = "Maintenance".to_string();
        maint.time = now - Duration::from_secs(10);
        maint.progress = Some(gitcomet_core::git_progress::GitProgressMeter::estimated(
            "Writing new pack",
            percent,
        ));
        repo.feedback_mut().hook_activity = vec![maint];
        repo.feedback_mut().hook_activity_rev = rev;
        apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
        draw_and_drain_test_window(cx);

        let percent_bounds = cx
            .debug_bounds("operation_progress_percent_733")
            .expect("estimated percent bounds");
        match est_percent_bounds {
            None => est_percent_bounds = Some(percent_bounds),
            Some(expected) => assert_eq!(
                (percent_bounds.origin, percent_bounds.size.width),
                (expected.origin, expected.size.width),
                "estimated percent bounds shifted at {percent}%"
            ),
        }
    }

    let mut pull_with_hook = running_hook_activity(735);
    pull_with_hook.label = "Pull".to_string();
    pull_with_hook.progress_lane = true;
    pull_with_hook.latest_line = "remote: Enumerating objects: 1200, done.".to_string();
    pull_with_hook.command = Some(Arc::from("git pull"));
    repo.feedback_mut().hook_activity = vec![pull_with_hook];
    repo.feedback_mut().hook_activity_rev = 16;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);
    if let Some(minimize) = cx.debug_bounds("hook_activity_minimize") {
        cx.simulate_click(minimize.center(), Modifiers::default());
        draw_and_drain_test_window(cx);
    }
    assert!(cx.debug_bounds("operation_progress_toast_735").is_some());
    assert!(cx.debug_bounds("operation_progress_count_735").is_none());

    cx.update(|_, app| {
        gitcomet_ui_kit::globals::set(
            app,
            crate::appearance::Appearance {
                ui_font_size_px: 24,
                ..crate::appearance::Appearance::default()
            },
        );
        view.update(app, |this, cx| {
            this.notify_font_preferences_changed(cx);
        });
    });
    let mut large_font_fetch = running_fetch(733, Some(90));
    large_font_fetch.time = now - Duration::from_secs(175);
    large_font_fetch.latest_line =
        "Receiving objects:  90% (854840/947019), 1.13 GiB | 10.33 MiB/s".to_string();
    repo.feedback_mut().hook_activity = vec![large_font_fetch];
    repo.feedback_mut().hook_activity_rev = 17;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    let toast = cx
        .debug_bounds("operation_progress_toast_733")
        .expect("large-font toast bounds");
    let count_bounds = cx
        .debug_bounds("operation_progress_count_733")
        .expect("large-font count bounds");
    let bytes_bounds = cx
        .debug_bounds("operation_progress_bytes_733")
        .expect("large-font bytes bounds");
    let speed_bounds = cx
        .debug_bounds("operation_progress_speed_733")
        .expect("large-font speed bounds");
    assert!(count_bounds.right() <= toast.right(), "{count_bounds:?}");
    assert!(bytes_bounds.right() <= toast.right(), "{bytes_bounds:?}");
    assert!(speed_bounds.right() <= toast.right(), "{speed_bounds:?}");
}

#[gpui::test]
fn fetch_progress_card_keeps_its_height_from_the_first_frame(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let repo_id = RepoId(734);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_operation_progress_height",
            std::process::id()
        )),
        &CommitId("7347347347347347".into()),
    );

    let now = std::time::SystemTime::now();
    // Every phase a fetch passes through, from before git reports anything.
    let phases: [(Option<(&str, Option<u8>)>, &str); 6] = [
        (None, ""),
        (None, "From github.com:example/app"),
        (
            Some(("Enumerating objects", None)),
            "remote: Enumerating objects: 1200",
        ),
        (
            Some(("Receiving objects", Some(1))),
            "Receiving objects:   1% (9/947019), 980.00 KiB",
        ),
        (
            Some(("Receiving objects", Some(90))),
            "Receiving objects:  90% (854840/947019), 1.13 GiB | 10.33 MiB/s",
        ),
        (
            Some(("Resolving deltas", Some(45))),
            "Resolving deltas:  45% (4500/10000)",
        ),
    ];
    let mut first_height = None;
    for (rev, (meter, line)) in phases.into_iter().enumerate() {
        let mut fetch = running_fetch(734, None);
        fetch.time = now - Duration::from_secs(5);
        fetch.progress =
            meter.map(
                |(title, percent)| gitcomet_core::git_progress::GitProgressMeter {
                    title: Arc::from(title),
                    percent,
                    estimated: false,
                },
            );
        fetch.latest_line = line.to_string();
        repo.feedback_mut().hook_activity = vec![fetch];
        repo.feedback_mut().hook_activity_rev = rev as u64 + 1;
        apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
        draw_and_drain_test_window(cx);

        let toast = cx
            .debug_bounds("operation_progress_toast_734")
            .unwrap_or_else(|| panic!("toast at phase {rev}"));
        assert!(
            cx.debug_bounds("operation_progress_bar_734").is_some(),
            "bar from the first frame, phase {rev}"
        );
        match first_height {
            None => first_height = Some(toast.size.height),
            Some(height) => assert_eq!(toast.size.height, height, "height at phase {rev}"),
        }
    }
}

#[gpui::test]
fn clone_progress_card_keeps_percentage_steady(cx: &mut gpui::TestAppContext) {
    gitcomet_ui_kit::test_support::use_real_text_backend(cx);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let dest = Arc::new(std::env::temp_dir().join("clone_steady_test"));
    let mut expected_percent_bounds = None;
    for (seq, percent) in [(1_u64, 0_u8), (2, 9), (3, 45), (4, 100)] {
        let mut state = AppState::test_default();
        state.clone = Some(gitcomet_state::model::CloneOpState {
            url: Arc::from("file:///tmp/repo.git"),
            dest: Arc::clone(&dest),
            status: gitcomet_state::model::CloneOpStatus::Running,
            progress: gitcomet_state::model::CloneProgressMeter {
                stage: gitcomet_state::model::CloneProgressStage::RemoteObjects,
                percent,
            },
            seq,
            output_tail: Default::default(),
        });
        apply_state(cx, &view, Arc::new(state));
        draw_and_drain_test_window(cx);
        let bounds = cx
            .debug_bounds("clone_progress_percent")
            .expect("clone progress percent bounds");
        match expected_percent_bounds {
            None => expected_percent_bounds = Some(bounds),
            Some(expected) => assert_eq!(
                (bounds.origin, bounds.size.width),
                (expected.origin, expected.size.width),
                "clone percent bounds shifted at {percent}%"
            ),
        }
    }
}

/// Publications rebuild operation progress only when some repository's
/// feedback changed. A background repository's operation finishing is such a
/// change; a maintenance recommendation is not feedback and still shows on the
/// publication that carries it.
#[gpui::test]
fn progress_follows_feedback_while_other_state_changes_beside_it(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    let fixture = |id: u64| {
        shortcut_fixture_repo(
            RepoId(id),
            &std::env::temp_dir().join(format!(
                "gitcomet_ui_test_{}_shared_feedback_{id}",
                std::process::id()
            )),
            &CommitId(format!("{id}{id}{id}{id}").into()),
        )
    };
    let lane_len = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            view.read(app)
                .toast_host
                .read(app)
                .operation_progress_for_tests()
                .len()
        })
    };
    let active = fixture(760);
    let mut background = fixture(761);
    background
        .feedback_mut()
        .hook_activity
        .push(running_fetch(761, Some(10)));
    background.feedback_mut().hook_activity_rev = 1;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(RepoId(760), active.clone(), background.clone()),
    );
    draw_and_drain_test_window(cx);
    assert_eq!(lane_len(cx), 1);

    let mut recommended = active;
    recommended.common_dir = Some(Arc::from(std::path::Path::new("/tmp/shared-feedback/.git")));
    recommended.maintenance.recommended = true;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(RepoId(760), recommended.clone(), background.clone()),
    );
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds("maintenance_recommendation_760").is_some(),
        "a recommendation beside unchanged feedback shows"
    );
    assert_eq!(lane_len(cx), 1, "unchanged feedback keeps its progress");

    background.feedback_mut().hook_activity.clear();
    background.feedback_mut().hook_activity_rev = 2;
    apply_state(
        cx,
        &view,
        hook_activity_state_for_two_repos(RepoId(760), recommended, background),
    );
    draw_and_drain_test_window(cx);
    assert_eq!(
        lane_len(cx),
        0,
        "the background repository's finished operation leaves the lane"
    );
}

#[gpui::test]
fn progress_already_reported_when_the_window_attaches_is_shown(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut repo = shortcut_fixture_repo(
        RepoId(762),
        &std::env::temp_dir().join(format!(
            "gitcomet_ui_test_{}_progress_at_attach",
            std::process::id()
        )),
        &CommitId("7627627627627627".into()),
    );
    repo.feedback_mut()
        .hook_activity
        .push(running_fetch(762, Some(30)));
    repo.feedback_mut().hook_activity_rev = 1;
    store.replace_snapshot_for_test(app_state_with_active_repo(repo));
    let (view, cx) = cx.add_window_view(|window, cx| {
        super::super::GitCometView::new(store, events, None, window, cx)
    });
    draw_and_drain_test_window(cx);
    let lane = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .operation_progress_for_tests()
            .len()
    });
    assert_eq!(lane, 1);
}

fn running_post_merge_pull(operation_id: u64) -> GitHookOperation {
    let mut operation = running_hook_activity(operation_id);
    operation.label = "Pull".to_string();
    operation.hooks[0].name = "post-merge".to_string();
    operation
}

fn finish_post_merge_pull(operation: &mut GitHookOperation, hook_passed: bool) {
    let (operation_status, hook_status, exit_code) = if hook_passed {
        (
            GitHookOperationStatus::Succeeded,
            GitHookRunStatus::Succeeded,
            0,
        )
    } else {
        (
            GitHookOperationStatus::SucceededWithHookFailure,
            GitHookRunStatus::Failed,
            1,
        )
    };
    operation.status = operation_status;
    operation.duration = Some(Duration::from_secs(1));
    let hook = &mut operation.hooks[0];
    hook.status = hook_status;
    hook.exit_code = Some(exit_code);
    hook.duration = Some(Duration::from_secs(1));
}

struct AutoOpenOutcome {
    open_while_running: bool,
    open_after: bool,
    notices: usize,
}

fn run_post_merge_pull(
    cx: &mut gpui::TestAppContext,
    mode: gitcomet_state::model::GitActivityAutoOpen,
    repo_number: u64,
    prepare: impl FnOnce(&mut GitCometView) + 'static,
    finish: impl FnOnce(&mut GitHookOperation),
    before_draw: impl FnOnce(&mut GitCometView) + 'static,
) -> AutoOpenOutcome {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.update_ui_preferences(cx, move |preferences| {
                preferences.activity.auto_open = mode;
            });
        });
    });
    let repo_id = RepoId(repo_number);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join(format!("activity-auto-open-{repo_number}")),
        &CommitId(format!("{repo_number:016}").into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));

    repo.feedback_mut()
        .hook_activity
        .push(running_post_merge_pull(repo_number));
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    draw_and_drain_test_window(cx);
    let open_while_running = cx.debug_bounds("hook_activity_panel").is_some();

    cx.update(|_window, app| view.update(app, |view, _cx| prepare(view)));
    finish(&mut repo.feedback_mut().hook_activity[0]);
    repo.feedback_mut().hook_activity_rev = 2;
    let finished = app_state_with_active_repo(repo);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.store.replace_snapshot_for_test(Arc::clone(&finished));
            push_test_state(this, finished, cx);
        });
    });
    cx.update(|window, app| {
        view.update(app, |this, _cx| before_draw(this));
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    draw_and_drain_test_window(cx);
    AutoOpenOutcome {
        open_while_running,
        open_after: cx.debug_bounds("hook_activity_panel").is_some(),
        notices: cx.update(|_window, app| {
            view.read(app)
                .toast_host
                .read(app)
                .hook_activity_notice_count_for_test(repo_id)
        }),
    }
}

fn pull_with_post_merge_hook(
    cx: &mut gpui::TestAppContext,
    mode: gitcomet_state::model::GitActivityAutoOpen,
    hook_passed: bool,
    repo_number: u64,
) -> AutoOpenOutcome {
    run_post_merge_pull(
        cx,
        mode,
        repo_number,
        |_view| {},
        |operation| finish_post_merge_pull(operation, hook_passed),
        |_view| {},
    )
}

#[gpui::test]
fn activity_opens_when_an_operation_starts_by_default(cx: &mut gpui::TestAppContext) {
    let outcome = pull_with_post_merge_hook(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnStart,
        true,
        760,
    );
    assert!(outcome.open_while_running);
    assert!(outcome.open_after);
}

#[gpui::test]
fn activity_on_failure_stays_closed_while_a_hook_passes(cx: &mut gpui::TestAppContext) {
    let outcome = pull_with_post_merge_hook(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        true,
        761,
    );
    assert!(!outcome.open_while_running);
    assert!(!outcome.open_after);
    assert_eq!(outcome.notices, 1, "the completion notice still reports it");
}

#[gpui::test]
fn activity_on_failure_opens_in_place_of_the_failure_notice(cx: &mut gpui::TestAppContext) {
    let outcome = pull_with_post_merge_hook(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        false,
        762,
    );
    assert!(!outcome.open_while_running);
    assert!(outcome.open_after, "a failed hook opens the output");
    assert_eq!(outcome.notices, 0, "the open window replaces the notice");
}

#[gpui::test]
fn activity_never_leaves_a_failure_to_its_notice(cx: &mut gpui::TestAppContext) {
    let outcome = pull_with_post_merge_hook(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::Never,
        false,
        763,
    );
    assert!(!outcome.open_while_running);
    assert!(!outcome.open_after);
    assert_eq!(outcome.notices, 1, "the failure notice offers the output");
}

#[gpui::test]
fn activity_never_keeps_an_lfs_transfer_in_its_progress_notice(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_window, app| {
        view.update(app, |view, cx| {
            view.update_ui_preferences(cx, |preferences| {
                preferences.activity.auto_open = gitcomet_state::model::GitActivityAutoOpen::Never;
            });
        });
    });
    let repo_id = RepoId(764);
    let mut repo = shortcut_fixture_repo(
        repo_id,
        &std::env::temp_dir().join("activity-never-lfs"),
        &CommitId("764".into()),
    );
    apply_state(cx, &view, app_state_with_active_repo(repo.clone()));
    let mut operation = running_hook_activity(764);
    operation.hooks.clear();
    operation.label = "LFS fetch".into();
    operation.transfer = Some(gitcomet_core::git_operation::TransferProgress {
        direction: "download".into(),
        files_done: 1,
        files_total: 2,
        bytes_done: 1_000_000,
        bytes_total: 8_000_000,
        name: "a.bin".into(),
    });
    repo.feedback_mut().hook_activity = vec![operation];
    repo.feedback_mut().hook_activity_rev = 1;
    apply_state(cx, &view, app_state_with_active_repo(repo));
    draw_and_drain_test_window(cx);
    assert!(cx.debug_bounds("hook_activity_panel").is_none());
    assert!(cx.debug_bounds("hook_progress_toast").is_some());
}

#[gpui::test]
fn activity_on_failure_keeps_the_notice_when_reveal_commit_blocks_the_window(
    cx: &mut gpui::TestAppContext,
) {
    let outcome = run_post_merge_pull(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        765,
        |view| view.reveal_commit_open = true,
        |operation| finish_post_merge_pull(operation, false),
        |_view| {},
    );
    assert!(!outcome.open_after);
    assert_eq!(outcome.notices, 1, "the failure must still be reported");
}

#[gpui::test]
fn activity_on_failure_leaves_a_failure_after_passed_hooks_to_the_command_log(
    cx: &mut gpui::TestAppContext,
) {
    let outcome = run_post_merge_pull(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        766,
        |_view| {},
        |operation| {
            finish_post_merge_pull(operation, true);
            operation.status = GitHookOperationStatus::Failed;
        },
        |_view| {},
    );
    assert!(!outcome.open_after, "the command log reports this failure");
    assert_eq!(outcome.notices, 0);
}

#[gpui::test]
fn activity_on_failure_leaves_a_cancelled_operation_to_its_notice(cx: &mut gpui::TestAppContext) {
    let outcome = run_post_merge_pull(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        767,
        |_view| {},
        |operation| {
            finish_post_merge_pull(operation, true);
            operation.status = GitHookOperationStatus::Cancelled;
        },
        |_view| {},
    );
    assert!(!outcome.open_after);
    assert_eq!(outcome.notices, 1, "a stop keeps its warning notice");
}

#[gpui::test]
fn a_queued_open_that_finds_a_dialog_open_reports_the_failure_in_a_notice(
    cx: &mut gpui::TestAppContext,
) {
    let outcome = run_post_merge_pull(
        cx,
        gitcomet_state::model::GitActivityAutoOpen::OnFailure,
        768,
        |view| view.reveal_commit_open = true,
        |operation| finish_post_merge_pull(operation, false),
        |view| view.pending_hook_activity_open = Some((RepoId(768), GitOperationId(768))),
    );
    assert!(!outcome.open_after);
    assert_eq!(
        outcome.notices, 2,
        "the completion loop and the blocked render step each report the failure"
    );
}

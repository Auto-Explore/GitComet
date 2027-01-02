//! Errors as toasts that stay until closed, and the details dialog behind
//! their Show button.

use super::*;
use gitcomet_ui_kit::test_support::VisualTestContext;

const PUSH_FAILED: &str =
    "Push failed:\n\n    git push origin main\n\n     ! [rejected] main -> main (fetch first)";

fn open_view(cx: &mut gpui::TestAppContext) -> (Entity<GitCometView>, &mut VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::install_app_shortcuts_for_test(app, Arc::new(TestBackend));
        // Escape for dialogs is bound with the text-input keys.
        crate::app::bind_text_input_keys_for_test(app);
        let _ = window.draw(app);
        window.activate_window();
    });
    (view, cx)
}

fn report(cx: &mut VisualTestContext, view: &Entity<GitCometView>, message: &str) {
    let report = ErrorReport::message(None, message);
    cx.update(|_, app| view.update(app, |this, cx| this.report_error(report, cx)));
    draw_and_drain_test_window(cx);
}

/// `(toast id, message, count)`, newest first.
fn errors(cx: &mut VisualTestContext, view: &Entity<GitCometView>) -> Vec<(u64, String, u32)> {
    cx.update(|_, app| {
        view.read(app)
            .toast_host
            .read(app)
            .error_notices()
            .into_iter()
            .map(|(id, notice)| (id, notice.message.clone(), notice.count))
            .collect()
    })
}

fn popover(cx: &mut VisualTestContext, view: &Entity<GitCometView>) -> Option<PopoverKind> {
    cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    })
}

/// Test-only selectors are built at runtime; `debug_bounds` wants `'static`.
fn selector(name: impl Into<String>) -> &'static str {
    Box::leak(name.into().into_boxed_str())
}

fn click(cx: &mut VisualTestContext, name: impl Into<String>) {
    let name = selector(name);
    let bounds = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} must be drawn"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn an_error_stays_merges_repeats_and_shows_its_details(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    report(cx, &view, PUSH_FAILED);
    report(cx, &view, PUSH_FAILED);
    let [(id, message, count)] = errors(cx, &view).try_into().expect("one error toast");
    assert_eq!(
        (message.as_str(), count),
        (PUSH_FAILED, 2),
        "a repeat bumps, never stacks"
    );
    assert!(
        cx.debug_bounds(selector(format!("toast_error_count_{id}")))
            .is_some()
    );

    click(cx, format!("toast_error_show_{id}"));
    assert_eq!(
        popover(cx, &view),
        Some(PopoverKind::ErrorDetails { toast_id: id })
    );
    let command = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .error_details_text_for_test(&format!("{id}_command"))
            .map(|input| input.read(app).text().to_string())
    });
    assert_eq!(command.as_deref(), Some("git push origin main"));
    click(cx, "error_details_copy");
    assert!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap()
            .contains("git push origin main")
    );
    cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app).toasts_for_tests(app);
        assert!(toasts.contains(&(
            components::ToastKind::Success,
            "Error details copied to clipboard".into()
        )));
    });
    assert!(
        cx.debug_bounds("error_details_rail").is_none(),
        "one error needs no list"
    );

    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    assert_eq!(popover(cx, &view), None, "Escape closes the dialog");
    assert_eq!(
        errors(cx, &view).len(),
        1,
        "closing the dialog keeps the error"
    );

    click(cx, format!("toast_error_show_{id}"));
    click(cx, "error_details_dismiss");
    assert!(errors(cx, &view).is_empty());
    assert_eq!(popover(cx, &view), None, "nothing left to show");
}

#[gpui::test]
fn errors_pushed_out_of_the_stack_stay_reachable(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    for ix in 0..5 {
        report(cx, &view, &format!("Fetch {ix} failed"));
    }
    assert_eq!(errors(cx, &view).len(), 5);
    let newest = errors(cx, &view)[0].0;
    assert!(
        cx.debug_bounds(selector(format!("toast_error_show_{newest}")))
            .is_some()
    );
    let oldest = errors(cx, &view)[4].0;
    assert!(
        cx.debug_bounds(selector(format!("toast_error_show_{oldest}")))
            .is_none(),
        "the stack shows three"
    );

    click(cx, "toast_more_errors");
    assert!(matches!(
        popover(cx, &view),
        Some(PopoverKind::ErrorDetails { .. })
    ));
    assert!(cx.debug_bounds("error_details_rail").is_some());

    // Picking another error in the list shows it.
    click(cx, format!("error_details_row_{oldest}"));
    let summary = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .error_details_text_for_test(&format!("{oldest}_summary"))
            .map(|input| input.read(app).text().to_string())
    });
    assert_eq!(summary.as_deref(), Some("Fetch 0 failed"));

    // Dismissing one keeps the dialog on the rest.
    click(cx, "error_details_dismiss");
    assert_eq!(errors(cx, &view).len(), 4);
    assert!(matches!(
        popover(cx, &view),
        Some(PopoverKind::ErrorDetails { .. })
    ));

    click(cx, "error_details_dismiss_all");
    assert!(errors(cx, &view).is_empty());
    assert_eq!(popover(cx, &view), None);
}

#[gpui::test]
fn closing_a_repo_drops_its_errors_only(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_view(cx);
    let (first_id, second_id) = (RepoId(9601), RepoId(9602));
    let mut first = opening_repo_state(first_id, Path::new("/tmp/error-repo-a"));
    first.open = Loadable::Ready(());
    first.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    let mut second = opening_repo_state(second_id, Path::new("/tmp/error-repo-b"));
    second.open = Loadable::Ready(());
    second.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    super::shortcuts::apply_state(
        cx,
        &view,
        Arc::new(AppState {
            repos: vec![first.clone(), second],
            active_repo: Some(first_id),
            ..AppState::test_default()
        }),
    );
    for (repo_id, message) in [
        (Some(first_id), "first repo failed"),
        (Some(second_id), "second repo failed"),
        (None, "app failed"),
    ] {
        let report = ErrorReport::message(repo_id, message);
        cx.update(|_, app| view.update(app, |this, cx| this.report_error(report, cx)));
    }
    super::shortcuts::apply_state(
        cx,
        &view,
        Arc::new(AppState {
            repos: vec![first],
            active_repo: Some(first_id),
            ..AppState::test_default()
        }),
    );
    let mut left = errors(cx, &view)
        .into_iter()
        .map(|(_, message, _)| message)
        .collect::<Vec<_>>();
    left.sort();
    assert_eq!(left, vec!["app failed", "first repo failed"]);
}

#[gpui::test]
fn review_errors_after_many_diagnostics_still_arrive(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::{DiagnosticEntry, DiagnosticKind};
    let (view, cx) = open_view(cx);
    let id = RepoId(9694);
    let mut repo = opening_repo_state(id, Path::new("/tmp/review-diagnostics"));
    for i in 0..200 {
        repo.feedback_mut().push_diagnostic(DiagnosticEntry {
            time: std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(i),
            kind: DiagnosticKind::Info,
            message: format!("old {i}"),
        });
    }
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo.clone(), id));
    cx.update(|_, app| {
        view.read(app).store.dispatch(Msg::ReportError {
            repo_id: Some(id),
            message: "new offline failure".into(),
        })
    });
    crate::view::test_support::drain_store_worker(&view, cx);
    let state = cx.update(|_, app| view.read(app).store.snapshot());
    // The window acknowledged the old diagnostics; only the new one waits.
    assert_eq!(state.repos[0].feedback.diagnostics.len(), 1);
    assert_eq!(state.repos[0].feedback.diagnostics_seq, 201);
    super::shortcuts::apply_state(cx, &view, state.clone());
    assert_eq!(errors(cx, &view).len(), 1);
    super::shortcuts::apply_state(cx, &view, state);
    assert_eq!(
        errors(cx, &view)[0].2,
        1,
        "an unchanged snapshot is not another error"
    );
}

#[gpui::test]
fn unrelated_error_toasts_remain_visible_during_authentication(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::{AuthPromptKind, AuthPromptState, AuthRetryOperation};
    let (view, cx) = open_view(cx);
    report(cx, &view, "Failed to save settings: disk full");
    let id = errors(cx, &view)[0].0;
    let mut state = AppState::test_default();
    state.auth_prompt = Some(AuthPromptState {
        generation: 1,
        challenge: None,
        status: AuthPromptStatus::AwaitingInput,
        kind: AuthPromptKind::UsernamePassword,
        output: Some("authentication failed".into()),
        operation: AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "https://example.test/repo.git".into(),
                dest: "/tmp/review-auth".into(),
                options: Default::default(),
            },
        },
    });
    super::shortcuts::apply_state(cx, &view, Arc::new(state));
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds(selector(format!("toast_error_show_{id}")))
            .is_some(),
        "an authentication prompt must not hide unrelated errors"
    );
    assert_eq!(
        errors(cx, &view).len(),
        1,
        "the existing error stays available during authentication"
    );
    report(cx, &view, "Fetch failed: Connection timed out");
    let new_id = errors(cx, &view)[0].0;
    assert!(
        cx.debug_bounds(selector(format!("toast_error_show_{new_id}")))
            .is_some(),
        "new unrelated failures must also remain visible during authentication"
    );
    super::shortcuts::apply_state(cx, &view, Arc::new(AppState::test_default()));
    draw_and_drain_test_window(cx);
    assert!(
        cx.debug_bounds(selector(format!("toast_error_show_{id}")))
            .is_some()
    );
}

#[gpui::test]
fn local_changes_blocking_pull_show_guidance_output_and_a_review_action(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::error::GitFailureId;
    use gitcomet_state::model::CommandLogEntry;
    let (view, cx) = open_view(cx);
    let repo_id = RepoId(9695);
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/pull-blocked-local-changes"));
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.history_state.selected_commit = Some(CommitId("abc123".into()));
    let output = "From github.com:example/repo\n * branch dev -> FETCH_HEAD\n\
error: Your local changes to the following files would be overwritten by merge:\n\
\tREADME.md\n\tcrates/app.rs\n\
Please commit your changes or stash them before you merge.\nAborting\n";
    repo.feedback_mut().push_command_result(CommandLogEntry {
        kind: gitcomet_state::model::CommandLogKind::Pull,
        time: std::time::SystemTime::UNIX_EPOCH,
        ok: false,
        command: "git -c fetch.pruneTags=false -C /tmp/pull-blocked-local-changes pull --no-prune -- origin refs/heads/main".into(),
        summary: "Pull failed".into(),
        stdout: "Updating abc123..def456\n".into(),
        stderr: output.into(),
        announce_success: true,
        handled_by_prompt: false,
        failure_id: Some(GitFailureId::WorktreeWouldBeOverwritten),
        hook_operation_id: None,
        source: gitcomet_state::model::CommandSource::User,
    });
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, repo_id));
    draw_and_drain_test_window(cx);
    let [(id, _, count)] = errors(cx, &view).try_into().expect("one terminal failure");
    assert_eq!(count, 1);
    cx.update(|_, app| {
        let notices = view.read(app).toast_host.read(app).error_notices();
        let notice = &notices[0].1;
        assert_eq!(notice.text.summary, "Pull blocked by local changes");
        assert_eq!(
            notice.text.preview(),
            Some("Commit or stash your changes, then pull again.")
        );
        assert_eq!(
            notice.actions,
            vec![ErrorAction::ReviewLocalChanges { repo_id }]
        );
        assert!(view.read(app).state.auth_prompt.is_none());
    });
    assert!(
        cx.debug_bounds(selector(format!("toast_error_review_{id}")))
            .is_some()
    );

    click(cx, format!("toast_error_show_{id}"));
    let details = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .error_details_text_for_test(&format!("{id}_details"))
            .expect("terminal output")
            .read(app)
            .text()
            .to_string()
    });
    assert!(details.contains("Updating abc123..def456"));
    assert!(details.contains(output.trim_end()));
    assert!(cx.debug_bounds("error_details_action_0").is_some());
    cx.simulate_keystrokes("escape");
    draw_and_drain_test_window(cx);
    cx.update(|_, app| view.update(app, |this, cx| this.set_details_collapsed(true, cx)));

    click(cx, format!("toast_error_review_{id}"));
    crate::view::test_support::drain_store_worker(&view, cx);
    cx.update(|_, app| {
        let root = view.read(app);
        let state = root.store.snapshot();
        assert_eq!(state.active_repo, Some(repo_id));
        assert!(state.repos[0].history_state.selected_commit.is_none());
        assert!(!root.details_collapsed);
        assert!(!root.documents_active);
        assert!(state.auth_prompt.is_none());
        assert_eq!(
            state.repos[0].feedback.command_log_seq, 1,
            "reviewing must not stash or retry"
        );
    });
}

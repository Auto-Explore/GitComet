use super::*;
use gitcomet_core::domain::SubmodulePointer;
use gitcomet_state::model::UnpushedSubmodulesPrompt;

const REPO: RepoId = RepoId(1);

fn unpushed_prompt() -> UnpushedSubmodulesPrompt {
    UnpushedSubmodulesPrompt {
        generation: 1,
        repo_id: REPO,
        pointers: vec![SubmodulePointer {
            path: "fixtures/syntax_test".into(),
            commit: CommitId("c41f9e2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        }],
        push: gitcomet_state::msg::RepoCommandKind::Push,
    }
}

fn one_repo_state(prompt: Option<UnpushedSubmodulesPrompt>) -> Arc<AppState> {
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/parent".into(),
        },
    );
    repo.open = Loadable::Ready(());
    Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(REPO),
        unpushed_submodules_prompt: prompt,
        ..AppState::test_default()
    })
}

fn open_window(
    cx: &mut gpui::TestAppContext,
) -> (Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|window, _| window.activate_window());
    push_state(&view, one_repo_state(None), cx);
    (view, cx)
}

fn push_state(view: &Entity<GitCometView>, state: Arc<AppState>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            test_support::push_test_state(view, state, cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn terminal_prompt() -> TerminalShutdownPrompt {
    TerminalShutdownPrompt {
        action: TerminalShutdownAction::CloseWindow,
        summary: TerminalShutdownSummary {
            terminal_count: 1,
            running_command_count: 1,
            repo_names: vec![],
        },
    }
}

/// Each close confirmation, as the popover the host shows for it.
fn confirmations(cx: &mut gpui::VisualTestContext) -> [PopoverKind; 4] {
    let window_id = cx.update(|window, _| window.window_handle().window_id());
    [
        PopoverKind::UnsavedFileEditsConfirm(UnsavedFileEditsPrompt {
            action: UnsavedFileEditsAction::CloseWindow(window_id),
            files: vec!["a.txt".into()],
            waiting_for_writes: false,
        }),
        PopoverKind::TerminalShutdownConfirm(terminal_prompt()),
        PopoverKind::CloseGuardConfirm(CloseGuardPrompt {
            action: TerminalShutdownAction::CloseWindow,
            reasons: vec!["A task is still running.".into()],
        }),
        PopoverKind::CloseDeletesConfirm,
    ]
}

/// A close attempt asking about one running delete, shown by `view`.
fn ask_about_a_running_delete(view: &GitCometView, cx: &mut gpui::Context<GitCometView>) {
    use crate::view::close_deletes::{self, CloseDeletesAction, DeleteRow};
    use gitcomet_core::filesystem::{Operation, Request};
    let running = DeleteRow::for_request(&Request::new(Operation::Trash {
        sources: vec!["/parent/a.txt".into()],
    }));
    let action = CloseDeletesAction::CloseWindow(view.window_handle.window_id());
    let shown_by = close_deletes::request(action, Some(running), cx.weak_entity(), cx);
    assert!(shown_by.is_some());
}

/// Queues the confirmation where the close path does; the next render opens it.
fn queue(view: &Entity<GitCometView>, kind: &PopoverKind, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            match kind.clone() {
                PopoverKind::UnsavedFileEditsConfirm(prompt) => {
                    view.pending_unsaved_file_edits_prompt = Some(prompt)
                }
                PopoverKind::TerminalShutdownConfirm(prompt) => {
                    view.pending_terminal_shutdown_prompt = Some(prompt)
                }
                PopoverKind::CloseGuardConfirm(prompt) => {
                    view.pending_close_guard_prompt = Some(prompt)
                }
                PopoverKind::CloseDeletesConfirm => ask_about_a_running_delete(view, cx),
                other => panic!("{other:?} is not a close confirmation"),
            }
            cx.notify();
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn open_kind(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> Option<PopoverKind> {
    cx.update(|_, app| test_support::popover_kind(view.read(app), app))
}

fn close_popover(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    cx.update(|_, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| host.close_popover(cx));
    });
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn click_at(cx: &mut gpui::VisualTestContext, position: gpui::Point<Pixels>) {
    cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(
        position,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        position,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    test_support::redraw(cx);
}

fn bounds(cx: &mut gpui::VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should render"))
}

#[gpui::test]
fn a_close_confirmation_dims_the_window_and_takes_the_clicks_behind_it(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx);
    let add_repo = bounds(cx, "add_repo_menu").center();

    // Without a dialog the control under that point answers the click.
    click_at(cx, add_repo);
    assert_eq!(open_kind(&view, cx), Some(PopoverKind::AddRepoMenu));
    close_popover(&view, cx);
    assert_eq!(open_kind(&view, cx), None);

    let viewport = cx.update(|window, _| window.viewport_size());
    for kind in confirmations(cx) {
        queue(&view, &kind, cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind));

        let scrim = bounds(cx, "close_confirmation_scrim");
        // Everything inside the window's one-pixel frame.
        let frame = px(1.0);
        assert!(scrim.left() <= frame && scrim.top() <= frame, "{kind:?}");
        assert!(scrim.right() >= viewport.width - frame, "{kind:?}");
        assert!(scrim.bottom() >= viewport.height - frame, "{kind:?}");
        let dialog = bounds(cx, "app_popover");
        assert!(scrim.contains(&add_repo) && !dialog.contains(&add_repo));

        click_at(cx, add_repo);
        assert_eq!(
            open_kind(&view, cx).as_ref(),
            Some(&kind),
            "a click outside the dialog neither closes it nor reaches the control behind"
        );

        close_popover(&view, cx);
        assert_eq!(open_kind(&view, cx), None);
    }
}

#[gpui::test]
fn a_close_confirmation_covers_the_toasts(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let errors = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| view.read(app).toast_host.read(app).error_notices().len())
    };
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.push_toast(components::ToastKind::Error, "It failed.".into(), cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    let toast_id = cx.update(|_, app| view.read(app).toast_host.read(app).error_notices()[0].0);
    let close_selector: &'static str = format!("toast_close_{toast_id}").leak();
    let toast_close = bounds(cx, close_selector).center();

    // Centered, as a dialog a later change may open: it is no anchored
    // overlay, and still has to paint above the toasts.
    let [_, _, guard, _] = confirmations(cx);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(guard.clone(), window, cx)
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(open_kind(&view, cx).as_ref(), Some(&guard));
    assert!(!bounds(cx, "app_popover").contains(&toast_close));
    assert!(
        cx.debug_bounds("modal_scrim").is_none(),
        "the click-to-dismiss scrim is not drawn under a close confirmation"
    );

    click_at(cx, toast_close);
    assert_eq!(errors(cx), 1, "the toast is behind the scrim");
    assert_eq!(open_kind(&view, cx).as_ref(), Some(&guard));

    let cancel = bounds(cx, "close_guard_cancel").center();
    click_at(cx, cancel);
    assert_eq!(open_kind(&view, cx), None);
    click_at(cx, toast_close);
    assert_eq!(
        errors(cx),
        0,
        "the same click dismisses the toast afterwards"
    );
}

#[gpui::test]
fn a_prompt_arriving_under_a_close_confirmation_opens_after_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let [_, terminal, _, _] = confirmations(cx);
    queue(&view, &terminal, cx);
    assert_eq!(open_kind(&view, cx).as_ref(), Some(&terminal));

    // A push that stopped for unpushed submodules asks while the dialog is up.
    let prompt = unpushed_prompt();
    push_state(&view, one_repo_state(Some(prompt.clone())), cx);
    assert_eq!(
        open_kind(&view, cx).as_ref(),
        Some(&terminal),
        "the close confirmation stays up"
    );
    cx.update(|_, app| {
        let view = view.read(app);
        assert_eq!(
            view.pending_submodule_prompts.unpushed,
            Some(prompt.clone())
        );
        assert!(view.close_confirmation_open_or_queued(app));
    });

    let cancel = bounds(cx, "terminal_shutdown_cancel").center();
    click_at(cx, cancel);
    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::UnpushedSubmodulesConfirm(prompt)),
        "the prompt it held back opens once it is answered"
    );
}

#[gpui::test]
fn two_prompts_queued_during_a_close_each_wait_for_an_answer(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let [_, terminal, _, _] = confirmations(cx);
    queue(&view, &terminal, cx);
    let mut state = one_repo_state(Some(unpushed_prompt()));
    Arc::make_mut(&mut state).branch_exists_prompt =
        Some(gitcomet_state::model::BranchExistsPromptState {
            repo_id: REPO,
            name: "feature".into(),
            target: "HEAD".into(),
            operation: gitcomet_state::model::BranchExistsPromptOperation::CreateBranch,
        });
    push_state(&view, state, cx);
    assert_eq!(open_kind(&view, cx), Some(terminal));
    close_popover(&view, cx);
    test_support::redraw(cx);
    assert!(matches!(
        open_kind(&view, cx),
        Some(PopoverKind::BranchExistsPrompt { .. })
    ));
    close_popover(&view, cx);
    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::UnpushedSubmodulesConfirm(unpushed_prompt()))
    );
}

#[gpui::test]
fn a_trust_check_finished_behind_a_close_does_not_open_a_stale_spinner(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_state::model::{SubmoduleTrustCheckOperation, SubmoduleTrustCheckState};
    let (view, cx) = open_window(cx);
    let [_, terminal, _, _] = confirmations(cx);
    queue(&view, &terminal, cx);
    let mut state = one_repo_state(None);
    Arc::make_mut(&mut state).submodule_trust_check_pending = Some(SubmoduleTrustCheckState {
        repo_id: REPO,
        operation: SubmoduleTrustCheckOperation::Update,
    });
    push_state(&view, state, cx);
    push_state(&view, one_repo_state(None), cx);
    assert_eq!(open_kind(&view, cx), Some(terminal));
    close_popover(&view, cx);
    assert_eq!(open_kind(&view, cx), None);
}

#[gpui::test]
fn a_queued_close_confirmation_holds_back_a_prompt_of_the_same_render(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx);
    let [_, _, guard, _] = confirmations(cx);
    let prompt = unpushed_prompt();
    // Both arrive before one render: neither order may put the prompt on top.
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let PopoverKind::CloseGuardConfirm(guard) = guard.clone() else {
                unreachable!()
            };
            view.pending_close_guard_prompt = Some(guard);
            test_support::push_test_state(view, one_repo_state(Some(prompt.clone())), cx);
        })
    });
    cx.run_until_parked();
    test_support::redraw(cx);
    assert_eq!(open_kind(&view, cx).as_ref(), Some(&guard));

    close_popover(&view, cx);
    assert_eq!(
        open_kind(&view, cx),
        Some(PopoverKind::UnpushedSubmodulesConfirm(prompt))
    );
}

#[gpui::test]
fn closing_the_last_repository_tab_leaves_a_close_confirmation_open(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let no_repos = || Arc::new(AppState::test_default());

    // Any other popover goes with the last tab.
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_popover_centered(PopoverKind::KeyboardShortcuts, window, cx)
        })
    });
    test_support::redraw(cx);
    assert_eq!(open_kind(&view, cx), Some(PopoverKind::KeyboardShortcuts));
    push_state(&view, no_repos(), cx);
    assert_eq!(open_kind(&view, cx), None);

    push_state(&view, one_repo_state(None), cx);
    for kind in confirmations(cx) {
        queue(&view, &kind, cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind));
        push_state(&view, no_repos(), cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind), "still asking");
        assert!(bounds(cx, "close_confirmation_scrim").size.width > px(0.0));

        close_popover(&view, cx);
        push_state(&view, one_repo_state(None), cx);
    }
}

fn toggle_workspace_picker(view: &Entity<GitCometView>, cx: &mut gpui::VisualTestContext) {
    // What the Open Workspace chord runs.
    cx.update(|window, app| view.update(app, |view, cx| view.toggle_workspace_picker(window, cx)));
    cx.run_until_parked();
    test_support::redraw(cx);
}

#[gpui::test]
fn a_chord_opened_popover_does_not_replace_a_close_confirmation(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let picker = PopoverKind::RepoPicker {
        scope: RepoPickerScope::WorkspacesOnly,
    };
    toggle_workspace_picker(&view, cx);
    assert_eq!(open_kind(&view, cx).as_ref(), Some(&picker));
    close_popover(&view, cx);

    for kind in confirmations(cx) {
        queue(&view, &kind, cx);
        toggle_workspace_picker(&view, cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind));
        close_popover(&view, cx);
    }
}

#[gpui::test]
fn a_close_confirmation_keeps_keyboard_focus_above_background_commands(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = open_window(cx);
    install_app_shortcuts_for_test(cx, Arc::new(TestBackend));
    for kind in confirmations(cx) {
        queue(&view, &kind, cx);
        let focus = cx.update(|window, app| window.focused(app));
        for chord in ["secondary-p", "secondary-g"] {
            cx.simulate_keystrokes(chord);
            test_support::redraw(cx);
            assert!(
                !command_palette_is_open(cx, &view),
                "{chord} under {kind:?}"
            );
            assert!(!reveal_commit_is_open(cx, &view), "{chord} under {kind:?}");
            assert_eq!(cx.update(|window, app| window.focused(app)), focus);
            assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind));
        }
        close_popover(&view, cx);
    }
    cx.simulate_keystrokes("secondary-p");
    test_support::redraw(cx);
    assert!(command_palette_is_open(cx, &view));
    let [_, terminal, _, _] = confirmations(cx);
    queue(&view, &terminal, cx);
    assert!(!command_palette_is_open(cx, &view));
    assert_eq!(open_kind(&view, cx), Some(terminal));
}

#[gpui::test]
fn a_close_confirmation_replaces_another(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let [unsaved, terminal, guard, _] = confirmations(cx);
    // The close path asks its questions one after another.
    for kind in [&unsaved, &guard, &terminal, &unsaved] {
        queue(&view, kind, cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(kind));
    }
}

#[gpui::test]
fn a_close_confirmation_opens_in_the_middle_of_the_window(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    for kind in confirmations(cx) {
        queue(&view, &kind, cx);
        assert_eq!(open_kind(&view, cx).as_ref(), Some(&kind));
        let dialog = bounds(cx, "app_popover");
        assert!(
            (dialog.center().x - viewport.width / 2.0).abs() <= px(1.0),
            "{kind:?} is centred: {dialog:?} in {viewport:?}"
        );
        close_popover(&view, cx);
    }
}

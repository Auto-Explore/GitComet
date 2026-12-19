use super::*;
use gitcomet_core::domain::{CommitId, RepoSpec};
use gitcomet_state::model::{AppState, AutoFetchStatus, Loadable, RepoState};

#[gpui::test]
fn diff_mode_menu_follows_the_pane_when_the_preference_differs(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_content_mode(DiffContentMode::Collapsed, cx);
            view.set_diff_case_mode(DiffCaseMode::Sensitive, cx);
            view.popover_host.update(cx, |host, cx| {
                host.diff_renderer.update(cx, |pane, cx| {
                    pane.set_diff_content_mode(DiffContentMode::Full, cx);
                    pane.set_diff_case_mode(DiffCaseMode::Ignore, cx);
                });
                let menu = host
                    .context_menu_model(&PopoverKind::DiffMenu(DiffMenu::ContentMode), cx)
                    .expect("diff mode menu");
                let checked: Vec<_> = menu
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        ContextMenuItem::Entry {
                            label,
                            icon: Some(_),
                            ..
                        } => Some(label.as_ref()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(checked, [DiffContentMode::Full.label()]);
                assert!(menu.items.iter().any(|item| matches!(
                    item,
                    ContextMenuItem::Entry { icon: None, action, disabled_reason: None, .. }
                        if matches!(action.as_ref(), ContextMenuAction::SetDiffStream { on: true })
                )));

                let actions = host
                    .context_menu_model(&PopoverKind::DiffMenu(DiffMenu::Actions), cx)
                    .expect("diff actions menu");
                assert!(actions.items.iter().any(|item| matches!(
                    item,
                    ContextMenuItem::Entry { icon: Some(_), action, disabled_reason: None, .. }
                        if matches!(action.as_ref(), ContextMenuAction::SetDiffCaseMode {
                            mode: DiffCaseMode::Sensitive
                        })
                )));
            });
        });
    });
}

#[gpui::test]
fn a_pane_without_a_stream_does_not_offer_scrolling_through_all_files(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                let offers = |host: &PopoverHost, cx: &gpui::Context<PopoverHost>| {
                    host.context_menu_model(&PopoverKind::DiffMenu(DiffMenu::ContentMode), cx)
                        .expect("diff mode menu")
                        .items
                        .iter()
                        .any(|item| {
                            matches!(
                                item,
                                ContextMenuItem::Entry { action, .. }
                                    if matches!(
                                        action.as_ref(),
                                        ContextMenuAction::SetDiffStream { .. }
                                    )
                            )
                        })
                };
                assert!(offers(host, cx), "the window's own pane has the stream");
                host.diff_renderer
                    .update(cx, |pane, _| pane.stream.view = None);
                assert!(
                    !offers(host, cx),
                    "a pane given no stream, as a hosted one is, cannot switch the window's"
                );
            });
        });
    });
}

fn open_repository() -> AppState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: std::path::PathBuf::from("/tmp/gitcomet-menu-models"),
        },
    );
    repo.open = Loadable::Ready(());
    AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    }
}

fn failed_auto_fetch(state: &mut AppState, message: &str) {
    state.remote_settings.auto_fetch.enabled = true;
    state.repos[0].auto_fetch.status = AutoFetchStatus::Failed {
        at: SystemTime::UNIX_EPOCH,
        error: Error::new(ErrorKind::Backend(message.to_string())),
    };
}

/// An open menu repaints when its model changes, so what a menu must follow
/// is pinned on its model: a pending lease in Push, and the text of the last
/// automatic fetch failure in Pull.
#[gpui::test]
fn picker_models_follow_the_state_they_show(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut model_changes = |kind: PopoverKind, before: AppState, after: AppState| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.popover_host.update(cx, |host, cx| {
                    host.state = Arc::new(before);
                    let shown = host.context_menu_model(&kind, cx);
                    host.state = Arc::new(after);
                    shown != host.context_menu_model(&kind, cx)
                })
            })
        })
    };

    let mut leased = open_repository();
    leased.repos[0].pending.force_push_lease = Some(gitcomet_core::services::ForcePushLease {
        remote: "origin".to_string(),
        branch: "main".to_string(),
        expected: CommitId("1111111111111111111111111111111111111111".into()),
        local_branch: "main".to_string(),
        local_head: CommitId("2222222222222222222222222222222222222222".into()),
    });
    assert!(model_changes(
        PopoverKind::PushPicker,
        open_repository(),
        leased
    ));

    let (mut refused, mut timed_out) = (open_repository(), open_repository());
    failed_auto_fetch(&mut refused, "connection refused");
    failed_auto_fetch(&mut timed_out, "timed out");
    assert!(model_changes(
        PopoverKind::PullPicker,
        refused.clone(),
        timed_out
    ));
    assert!(!model_changes(
        PopoverKind::PullPicker,
        refused.clone(),
        refused
    ));
}

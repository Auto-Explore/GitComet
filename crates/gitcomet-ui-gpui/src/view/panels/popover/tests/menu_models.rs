use super::*;
use gitcomet_core::domain::{CommitId, RepoSpec};
use gitcomet_state::model::{AppState, AutoFetchStatus, Loadable, RepoState};

#[gpui::test]
fn diff_mode_controls_follow_the_pane_when_the_preference_differs(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let mut state = open_repository();
    state.repos[0].diff_state.diff_target = Some(gitcomet_core::domain::DiffTarget::working_tree(
        "main.rs".into(),
        DiffArea::Unstaged,
    ));
    store.replace_snapshot_for_test(Arc::new(state));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_diff_view_mode(DiffViewMode::Split, cx);
            view.set_diff_content_mode(DiffContentMode::Collapsed, cx);
            view.set_diff_case_mode(DiffCaseMode::Sensitive, cx);
            view.popover_host.update(cx, |host, cx| {
                host.diff_renderer.update(cx, |pane, cx| {
                    pane.set_diff_content_mode(DiffContentMode::Full, cx);
                    pane.set_diff_case_mode(DiffCaseMode::Ignore, cx);
                    pane.set_diff_view_mode(DiffViewMode::Inline, cx);
                });
                let actions = host
                    .context_menu_model(&PopoverKind::DiffMenu, cx)
                    .expect("diff actions menu");
                let modes = actions
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        ContextMenuItem::Segmented { segments, .. } => Some(
                            segments
                                .iter()
                                .map(|part| (part.label.as_ref(), part.selected))
                                .collect::<Vec<_>>(),
                        ),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    modes,
                    [
                        [("Full", true), ("Collapsed", false)],
                        [("Inline", true), ("Split", false)],
                    ]
                );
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
fn a_hosted_pane_offers_scrolling_through_all_files_only_while_it_follows_a_list(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_extension_api::{ChangeSource, DiffPaneOptions, Registry};
    cx.update(|app| {
        let registry = Registry::build(vec![Box::new(
            gitcomet_extension_example::review::ReviewExtension,
        )])
        .unwrap();
        crate::view::extension_host::install(registry, app);
    });
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let state = Arc::new(open_repository());
    store.replace_snapshot_for_test(Arc::clone(&state));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.ui_model
                .update(cx, |model, cx| model.set_state(state, cx))
        })
    });
    cx.run_until_parked();
    let (pane, list) = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        let source = ChangeSource::worktree(gitcomet_core::domain::DiffArea::Unstaged, false);
        let list = host
            .create_file_list(&repository, source, |_, _, _| {}, app)
            .unwrap();
        let target = gitcomet_core::domain::DiffTarget::working_tree(
            "a.rs".into(),
            gitcomet_core::domain::DiffArea::Unstaged,
        );
        let pane = host
            .create_diff_pane(&repository, target, DiffPaneOptions::default(), app)
            .unwrap();
        (pane, list)
    });
    cx.run_until_parked();
    let offers = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let renderer = pane
                .view()
                .downcast::<crate::view::hosted::diff_pane::DiffPaneView>()
                .unwrap_or_else(|_| panic!("a hosted diff pane"))
                .read(app)
                .renderer()
                .cloned()
                .expect("the pane's renderer");
            renderer.read(app).diff_stream_toggle_state(false).is_some()
        })
    };
    assert!(!offers(cx), "a hosted pane that follows no list");
    cx.update(|_, app| pane.set_file_list(Some(&list), app));
    assert!(offers(cx), "a hosted pane that follows a list");
    cx.update(|_, app| pane.set_file_list(None, app));
    assert!(!offers(cx), "the list was taken away");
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
        check_default_branch: false,
        expected_destinations: None,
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

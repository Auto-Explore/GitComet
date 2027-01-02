use super::*;

#[derive(Clone, Copy)]
enum Removal {
    Wheel,
    CachedWheel,
    Programmatic,
    Replace,
    Empty,
    HostClear,
    RemoveSignature,
    ClearComparisonMark,
    HideGraph,
}

fn tooltip_is_retracted_after_row_removal(
    cx: &mut gpui::TestAppContext,
    area: HistoryRowHoverArea,
    removal: Removal,
) {
    let (store, events) = AppStore::new_test(Arc::new(BlockingBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let page = Arc::new(log_page(
        (0..80)
            .map(|ix| commit(&format!("c{ix:02}"), &[], &format!("commit {ix:02}")))
            .collect(),
        None,
    ));
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/history-row-tooltip-removal"),
        },
    );
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.head_branch_rev = 1;
    repo.history_state.log = Loadable::Ready(page.clone());
    repo.history_state.log_rev = 1;
    repo.history_state.log = Loadable::Ready(page);
    repo.history_state.log_rev = 1;
    repo.history_state.commit_signatures = Arc::new(
        [(
            CommitId("c00".into()),
            gitcomet_core::domain::CommitSignature {
                status: gitcomet_core::domain::SignatureStatus::Good,
                format: gitcomet_core::domain::SignatureFormat::Ssh,
                signer: Some("Ada".into()),
                key_id: Some("test-key".into()),
            },
        )]
        .into_iter()
        .collect(),
    );
    repo.history_state.commit_signatures_rev = 1;
    if matches!(removal, Removal::ClearComparisonMark) {
        repo.navigation.comparison_mark = Some(gitcomet_state::model::ComparisonMark {
            commit_id: CommitId("c00".into()),
            label: "main".into(),
        });
    }
    if area == HistoryRowHoverArea::Worktree {
        use gitcomet_core::domain::Worktree;
        repo.worktrees = Loadable::Ready(Arc::new(vec![
            Worktree {
                path: repo.spec.workdir.clone(),
                bare: false,
                head: Some(CommitId("c01".into())),
                branch: Some("main".into()),
                detached: false,
                last_activity: None,
                missing: false,
                locked: None,
            },
            Worktree {
                path: repo.spec.workdir.join(".worktrees").join("cool-feature"),
                bare: false,
                head: Some(CommitId("c00".into())),
                branch: Some("cool-feature".into()),
                detached: false,
                last_activity: None,
                missing: false,
                locked: None,
            },
        ]));
        repo.worktrees_rev = 1;
    }
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(RepoId(1)),
        ..AppState::test_default()
    });
    set_history_view_state_for_tests(cx, &view, state.clone());
    ensure_history_cache_for_tests(cx, &view, state.clone());
    wait_until(cx, "first history row", |cx| {
        cx.debug_bounds("history_row_0").is_some()
    });
    let row = cx.debug_bounds("history_row_0").unwrap();
    let _cache_guard = matches!(removal, Removal::CachedWheel)
        .then(crate::view::enable_stable_cached_views_for_test);
    cx.update(|_, app| view.update(app, |_, cx| cx.notify()));
    for _ in 0..3 {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
    }
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    // Exercise the canvas listener, including its actual cell bounds.
    let mut hover = None;
    let mut x = row.right() - px(4.0);
    while x > row.left() {
        let position = point(x, row.center().y);
        cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
        cx.run_until_parked();
        if cx.update(|_, app| history.read(app).row_hover(app)) == Some((0, area)) {
            hover = Some(position);
            break;
        }
        x -= px(4.0);
    }
    let hover = hover.expect("requested tooltip cell should be hoverable");
    assert!(crate::view::test_support::tooltip_text(cx, &view).is_some());
    if area == HistoryRowHoverArea::Author {
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).as_deref(),
            Some("a")
        );
    }
    if area == HistoryRowHoverArea::Worktree {
        let path = Path::new(".worktrees").join("cool-feature");
        let expected = format!("a\nWorktree cool-feature ({})", path.display());
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).as_deref(),
            Some(expected.as_str()),
        );
    }
    if matches!(removal, Removal::HostClear) {
        cx.update(|_, app| {
            let host = history.read(app).tooltip_host.upgrade().unwrap();
            host.update(app, |host, cx| {
                host.clear_tooltip(cx);
            });
        });
        assert_eq!(crate::view::test_support::tooltip_text(cx, &view), None);
        cx.simulate_mouse_move(hover, None, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(
            crate::view::test_support::tooltip_text(cx, &view).is_some(),
            "hovering the same cell after an external clear must rearm its tooltip"
        );
        return;
    }
    match removal {
        Removal::HostClear => unreachable!(),
        Removal::HideGraph => cx.update(|_, app| {
            history.update(app, |history, cx| {
                history.set_history_column_preferences(false, true, true, true, cx);
            });
        }),
        Removal::ClearComparisonMark => {
            let mut next = (*state).clone();
            next.repos[0].navigation.comparison_mark = None;
            cx.update(|_, app| {
                let ui_model = view.read(app).ui_model.clone();
                ui_model.update(app, |model, cx| model.set_state(Arc::new(next), cx));
            });
        }
        Removal::RemoveSignature => {
            let mut next = (*state).clone();
            next.repos[0].history_state.commit_signatures = Arc::default();
            next.repos[0].history_state.commit_signatures_rev += 1;
            cx.update(|_, app| {
                let ui_model = view.read(app).ui_model.clone();
                ui_model.update(app, |model, cx| model.set_state(Arc::new(next), cx));
            });
        }
        Removal::Wheel | Removal::CachedWheel => cx.simulate_event(gpui::ScrollWheelEvent {
            position: hover,
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-600.0))),
            ..Default::default()
        }),
        Removal::Programmatic => cx.update(|window, app| {
            history.update(app, |history, cx| {
                history
                    .history_scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.0), px(-600.0)));
                cx.notify();
            });
            window.refresh();
        }),
        Removal::Replace | Removal::Empty => {
            let mut next = (*state).clone();
            let repo = &mut next.repos[0];
            let commits = match removal {
                Removal::Replace => vec![commit("replacement", &[], "replacement")],
                _ => Vec::new(),
            };
            let page = Arc::new(log_page(commits, None));
            repo.history_state.log = Loadable::Ready(page.clone());
            repo.history_state.log_rev += 1;
            repo.history_state.log = Loadable::Ready(page);
            repo.history_state.log_rev += 1;
            let next = Arc::new(next);
            set_history_view_state_for_tests(cx, &view, next.clone());
            ensure_history_cache_for_tests(cx, &view, next);
        }
    }
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    if matches!(
        removal,
        Removal::Wheel | Removal::CachedWheel | Removal::Programmatic
    ) {
        assert!(
            cx.debug_bounds("history_row_0").is_none(),
            "the owning row must leave the viewport"
        );
    }
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        None,
        "removing the owning row must retract its tooltip without a mouse move"
    );
    assert_eq!(cx.update(|_, app| history.read(app).row_hover(app)), None);
    cx.simulate_mouse_move(point(px(1.0), px(1.0)), None, gpui::Modifiers::default());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        crate::view::test_support::tooltip_text(cx, &view),
        None,
        "the removed row must not rearm the shared tooltip elsewhere"
    );
}

#[gpui::test]
fn cached_history_canvas_tooltip_clears_after_scroll(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Date, Removal::CachedWheel);
}

#[gpui::test]
fn author_node_tooltip_clears_after_cached_scroll(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Author, Removal::CachedWheel);
}

#[gpui::test]
fn author_node_tooltip_clears_when_the_graph_is_hidden(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Author, Removal::HideGraph);
}

#[gpui::test]
fn date_tooltip_clears_when_its_row_is_wheel_scrolled_away(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Date, Removal::Wheel);
}

#[gpui::test]
fn signature_tooltip_clears_when_its_row_is_wheel_scrolled_away(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Signature, Removal::Wheel);
}

#[gpui::test]
fn date_tooltip_clears_when_its_row_is_scrolled_programmatically(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Date, Removal::Programmatic);
}

#[gpui::test]
fn signature_tooltip_clears_when_its_row_is_replaced(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Signature, Removal::Replace);
}

#[gpui::test]
fn date_tooltip_clears_when_the_list_becomes_empty(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Date, Removal::Empty);
}

#[gpui::test]
fn a_row_tooltip_recovers_after_the_host_is_cleared_elsewhere(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Date, Removal::HostClear);
}

#[gpui::test]
fn removing_a_signature_badge_retracts_its_tooltip_without_mouse_movement(
    cx: &mut gpui::TestAppContext,
) {
    tooltip_is_retracted_after_row_removal(
        cx,
        HistoryRowHoverArea::Signature,
        Removal::RemoveSignature,
    );
}

#[gpui::test]
fn clearing_the_comparison_mark_retracts_its_tooltip_without_mouse_movement(
    cx: &mut gpui::TestAppContext,
) {
    tooltip_is_retracted_after_row_removal(
        cx,
        HistoryRowHoverArea::ComparisonMark,
        Removal::ClearComparisonMark,
    );
}

#[gpui::test]
fn worktree_commit_marker_shows_its_relative_folder(cx: &mut gpui::TestAppContext) {
    tooltip_is_retracted_after_row_removal(cx, HistoryRowHoverArea::Worktree, Removal::HideGraph);
}

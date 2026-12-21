use super::*;
use gitcomet_core::domain::CommitId;
use gitcomet_core::workspace_sync::{
    BranchSyncPlan, BranchSyncStatus, BranchTarget, RepositorySyncPreview, SyncIssue,
};
use gitcomet_state::workspace_sync::{SyncPhase, SyncTab, WorkspaceSync};
use gpui::{px, size};

fn branch(index: usize) -> BranchSyncPlan {
    let name = if index == 0 {
        "main".into()
    } else {
        format!("feature/long-branch-name-{index}")
    };
    let status = match index {
        2 => BranchSyncStatus::Diverged(UpstreamDivergence {
            ahead: 1,
            behind: 4,
        }),
        3 => BranchSyncStatus::Skipped("Local changes overlap the incoming update.".into()),
        _ => BranchSyncStatus::Ready(BranchTarget {
            commit: CommitId("b".repeat(40).into()),
            tracking_ref: format!("refs/remotes/origin/{name}"),
            incoming: 3,
            set_upstream: index == 1,
            remote_stamp: 42,
            alternative_refs: vec![],
        }),
    };
    let worktrees = match index {
        0 => vec!["/tmp/overview/repo1".into()],
        2 => vec!["/tmp/other-worktree".into()],
        _ => vec![],
    };
    BranchSyncPlan {
        local: CommitId("a".repeat(40).into()),
        worktrees,
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: name.clone(),
        }),
        name,
        status,
    }
}

fn review_state(count: usize) -> Arc<AppState> {
    review_with((0..count).map(branch).collect(), vec![])
}

fn review_with(branches: Vec<BranchSyncPlan>, issues: Vec<SyncIssue>) -> Arc<AppState> {
    let mut snapshot = state();
    let review = WorkspaceSync::review_for_test(
        SyncTab {
            repo_id: RepoId(1),
            workdir: "/tmp/overview/repo1".into(),
            live: true,
        },
        RepositorySyncPreview {
            common_dir: "/tmp/overview/repo1/.git".into(),
            fetch: None,
            branches,
            issues,
        },
    );
    Arc::make_mut(&mut snapshot).workspace_overview.sync = Some(Arc::new(review));
    snapshot
}

#[gpui::test]
fn branch_review_aligns_controls_and_keeps_actions_in_view_while_navigating(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.simulate_resize(size(px(1400.), px(860.)));
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, review_state(120), cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx)
            });
        });
    });
    redraw(cx);
    let bounds = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    assert_whole_rows(cx, "workspace_sync_line_1_0");
    let all = bounds(cx, "workspace_sync_toggle_all");
    let group = bounds(cx, "workspace_sync_toggle_group_1");
    let choice = bounds(cx, "workspace_sync_choice_1_0");
    assert_eq!(all.center().x, group.center().x);
    assert_eq!(group.center().x, choice.center().x);
    assert_eq!(
        bounds(cx, "workspace_sync_heading_branch").left(),
        bounds(cx, "workspace_sync_branch_name_1_0").left()
    );
    assert_eq!(
        bounds(cx, "workspace_sync_heading_status").left(),
        bounds(cx, "workspace_sync_status_1_0").left()
    );
    assert_eq!(
        bounds(cx, "workspace_sync_group_name_1").left(),
        bounds(cx, "workspace_sync_branch_name_1_0").left()
    );
    assert_eq!(
        bounds(cx, "workspace_sync_group_note_1").left(),
        bounds(cx, "workspace_sync_status_1_0").left()
    );
    assert!(cx.debug_bounds("workspace_sync_choice_1_1").is_some());
    assert!(cx.debug_bounds("workspace_sync_choice_1_2").is_none());
    assert!(cx.debug_bounds("workspace_sync_open_1_2").is_some());
    let status = bounds(cx, "workspace_sync_status_1_3");
    cx.simulate_mouse_move(status.center(), None, gpui::Modifiers::default());
    crate::view::tooltip::clear_visible_tooltip_text_for_test();
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::tooltip::tooltip_text_for_test().as_deref(),
        Some("Skipped\nLocal changes overlap the incoming update.")
    );
    let apply = bounds(cx, "workspace_sync_apply");
    cx.simulate_mouse_move(apply.center(), None, gpui::Modifiers::default());
    crate::view::tooltip::clear_visible_tooltip_text_for_test();
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::tooltip::tooltip_text_for_test().as_deref(),
        Some("Updates files in 1 worktree")
    );
    cx.simulate_keystrokes("left");
    redraw(cx);
    assert!(cx.debug_bounds("workspace_sync_branch_1_0").is_none());
    cx.simulate_keystrokes("right end");
    redraw(cx);
    assert!(cx.debug_bounds("workspace_sync_branch_1_119").is_some());
    assert_eq!(bounds(cx, "workspace_sync_apply"), apply);
    cx.simulate_keystrokes("home");
    for (width, height) in [(820., 565.), (600., 565.), (430., 565.), (430., 420.)] {
        cx.simulate_resize(size(px(width), px(height)));
        redraw(cx);
        let dialog = bounds(cx, "workspace_overview_dialog");
        assert_whole_rows(cx, "workspace_sync_line_1_0");
        let open = bounds(cx, "workspace_sync_open_1_0");
        let apply = bounds(cx, "workspace_sync_apply");
        assert!(
            dialog.left() >= px(0.) && dialog.right() <= px(width),
            "{dialog:?}"
        );
        assert!(open.right() <= dialog.right() && apply.right() <= dialog.right());
        assert!(bounds(cx, "workspace_overview_close").right() < apply.left());
        assert_eq!(
            bounds(cx, "workspace_sync_toggle_group_1").center().x,
            bounds(cx, "workspace_sync_choice_1_0").center().x
        );
        cx.simulate_keystrokes("end");
        redraw(cx);
        assert!(bounds(cx, "workspace_sync_line_1_119").bottom() <= apply.top());
        cx.simulate_keystrokes("home");
        redraw(cx);
        assert!(bounds(cx, "workspace_sync_line_1_0").top() > dialog.top());
    }

    largest_font(cx, &view);
    for (width, height) in [(430., 420.), (855., 260.)] {
        cx.simulate_resize(size(px(width), px(height)));
        redraw(cx);
        cx.simulate_keystrokes("end");
        redraw(cx);
        let viewport = bounds(cx, "workspace_sync_viewport");
        let last = bounds(cx, "workspace_sync_line_1_119");
        let apply = bounds(cx, "workspace_sync_apply");
        let dialog = bounds(cx, "workspace_overview_dialog");
        let close = bounds(cx, "workspace_overview_close");
        let confirmation = bounds(cx, "workspace_sync_confirmation");
        assert!(
            apply.right() <= dialog.right(),
            "button {apply:?}, close {close:?}, confirmation {confirmation:?} in {dialog:?}"
        );
        assert!(close.right() < apply.left());
        assert!(confirmation.size.width > px(0.));
        assert!(confirmation.bottom() <= apply.top() || confirmation.right() < apply.left());
        assert!(bounds(cx, "workspace_sync_toggle_all").bottom() <= viewport.top());
        assert!(
            last.top() >= viewport.top() - px(1.),
            "{last:?} in {viewport:?}"
        );
        assert!(last.bottom() <= viewport.bottom() + px(1.));
    }
}

#[gpui::test]
fn review_focus_follows_a_repository_when_earlier_branches_appear(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store.clone(), events, None, window, cx)
    });
    let mut snapshot = review_state(4);
    let overview = &mut Arc::make_mut(&mut snapshot).workspace_overview;
    let sync = Arc::make_mut(overview.sync.as_mut().unwrap());
    let mut linked = branch(0);
    linked.worktrees = vec!["/tmp/overview/repo3".into()];
    let other = WorkspaceSync::review_for_test(
        SyncTab {
            repo_id: RepoId(2),
            workdir: "/tmp/overview/repo2".into(),
            live: true,
        },
        RepositorySyncPreview {
            common_dir: "/tmp/overview/repo2/.git".into(),
            fetch: None,
            branches: vec![linked],
            issues: vec![],
        },
    );
    sync.repositories.extend(other.repositories);
    sync.phase = SyncPhase::Previewing;
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, snapshot.clone(), cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx)
            });
        });
    });
    redraw(cx);
    assert!(cx.debug_bounds("workspace_sync_branch_1_0").is_none());
    cx.simulate_keystrokes("down");
    redraw(cx);

    let overview = &mut Arc::make_mut(&mut snapshot).workspace_overview;
    overview.rev += 1;
    Arc::make_mut(overview.sync.as_mut().unwrap()).phase = SyncPhase::Review;
    store.replace_snapshot_for_test(snapshot.clone());
    cx.update(|_, app| {
        view.update(app, |this, cx| push_test_state(this, snapshot, cx));
    });
    redraw(cx);
    cx.simulate_keystrokes("space");
    store.barrier_for_test().recv().unwrap();
    let state = store.snapshot();
    let sync = state.workspace_overview.sync.as_ref().unwrap();
    assert_eq!(sync.selected_rows(), [(RepoId(1), 0)]);
    cx.simulate_keystrokes("down enter");
    store.barrier_for_test().recv().unwrap();
    assert_eq!(store.snapshot().active_repo, Some(RepoId(3)));
    redraw(cx);
    assert!(cx.debug_bounds("workspace_overview_dialog").is_none());
}

#[gpui::test]
fn recovery_review_aligns_the_warning_and_explains_the_required_selection(
    cx: &mut gpui::TestAppContext,
) {
    let mut main = branch(0);
    main.status = BranchSyncStatus::Recover {
        record: "record".into(),
        branch_advanced: false,
    };
    let snapshot = review_with(
        vec![main],
        vec![SyncIssue {
            worktree: None,
            reason: "An update was interrupted.".into(),
        }],
    );
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, snapshot, cx);
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_centered(PopoverKind::WorkspaceOverview, window, cx)
            });
        });
    });
    for width in [1400., 820., 430.] {
        cx.simulate_resize(size(px(width), px(860.)));
        redraw(cx);
        let heading = cx.debug_bounds("workspace_sync_heading_branch").unwrap();
        let warning = cx.debug_bounds("workspace_sync_note_label_1").unwrap();
        let name = cx.debug_bounds("workspace_sync_branch_name_1_0").unwrap();
        assert_eq!(heading.left(), warning.left());
        assert_eq!(name.left(), warning.left());
    }
    let footer = cx.debug_bounds("workspace_sync_confirmation").unwrap();
    cx.simulate_mouse_move(footer.center(), None, gpui::Modifiers::default());
    crate::view::tooltip::clear_visible_tooltip_text_for_test();
    crate::view::test_support::wait_for_native_tooltip(cx);
    assert_eq!(
        crate::view::tooltip::tooltip_text_for_test().as_deref(),
        Some("Select a worktree to recover")
    );
}

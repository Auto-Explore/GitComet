use super::super::worktree_picker;
use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{CommitId, Worktree};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use std::path::PathBuf;

const MAIN: &str = "/tmp/ws/main";
const FEATURE: &str = "/tmp/ws/feature";

fn sibling_folder(name: &str) -> String {
    Path::new(MAIN).with_file_name(name).display().to_string()
}

fn worktree(path: &str, branch: Option<&str>) -> Worktree {
    Worktree {
        bare: false,
        path: PathBuf::from(path),
        head: Some(CommitId(Arc::from(
            "399f41d0000000000000000000000000000000aa",
        ))),
        branch: branch.map(str::to_string),
        detached: branch.is_none(),
        last_activity: None,
        missing: false,
    }
}

fn repo_with_feature_worktree(repo_id: RepoId) -> RepoState {
    let mut repo = opening_repo_state(repo_id, Path::new(MAIN));
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree(MAIN, Some("main")),
        worktree(FEATURE, Some("feat/x")),
    ]));
    repo
}

fn open_view(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
    repo_id: RepoId,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        GitCometView::new(store, events, None, window, cx)
    });
    cx.update(|window, app| {
        crate::app::bind_text_input_keys_for_test(app);
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
        let _ = window.draw(app);
    });
    (view, cx)
}

fn open_popover(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    kind: PopoverKind,
) {
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(kind, gpui::point(px(120.0), px(72.0)), window, cx);
            });
        });
    });
    redraw(cx);
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    redraw(cx);
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} must be drawn"))
        .center();
    cx.simulate_mouse_down(center, MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, MouseButton::Left, gpui::Modifiers::default());
    redraw(cx);
}

fn popover_kind(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<PopoverKind> {
    cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    })
}

fn remove_confirm(repo_id: RepoId, branch: Option<&str>) -> PopoverKind {
    PopoverKind::worktree(
        repo_id,
        WorktreePopoverKind::RemoveConfirm {
            path: PathBuf::from(FEATURE),
            branch: branch.map(str::to_string),
        },
    )
}

#[gpui::test]
fn folder_availability_refreshes_the_tooltip_under_a_stationary_pointer(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    let (host, tooltip) = cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.open_popover_at(
                PopoverKind::worktree(
                    repo_id,
                    WorktreePopoverKind::Menu {
                        path: FEATURE.into(),
                        branch: Some("feat/x".to_owned()),
                    },
                ),
                point(px(120.), px(72.)),
                window,
                cx,
            );
            host.worktree_menu_location_task = None;
        });
        (host, view.read(app).tooltip_host_for_test())
    });
    redraw(cx);
    let row = cx
        .debug_bounds("context_menu_open_folder_location")
        .unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
    redraw(cx);
    let text = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| tooltip.read(app).tooltip_text_for_test())
    };
    assert_eq!(text(cx).as_deref(), Some("Checking the worktree folder."));
    for (available, expected) in [
        (true, None),
        (
            false,
            Some("The worktree folder could not be found or accessed."),
        ),
        (true, None),
    ] {
        cx.update(|_, app| {
            host.update(app, |host, cx| {
                host.worktree_menu_location = Some((FEATURE.into(), Some(available)));
                cx.notify();
            });
        });
        redraw(cx);
        assert_eq!(text(cx).as_deref(), expected);
    }
}

#[gpui::test]
fn worktree_branch_submenu_targets_the_selected_checkout(cx: &mut gpui::TestAppContext) {
    use crate::view::extension_host::ExtensionRefMenuEntry;

    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, _| {
            host.extension_ref_menu = std::rc::Rc::from([ExtensionRefMenuEntry {
                id: "review".into(),
                label: "Review\nthis branch".into(),
                icon: None,
                branches_only: true,
            }]);
        });
    });
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: FEATURE.into(),
                branch: Some("feat/x".to_owned()),
            },
        ),
    );

    assert!(cx.debug_bounds("context_menu_remove_worktree").is_some());
    assert!(
        cx.debug_bounds("context_menu_entry_detail_Local branch")
            .is_some()
    );
    assert!(cx.debug_bounds("context_menu_delete_branch").is_none());
    click(cx, "context_menu_local_branch");
    assert!(cx.debug_bounds("context_menu_review_this_branch").is_some());
    assert!(cx.debug_bounds("context_menu_open_worktree").is_none());
    assert!(
        cx.debug_bounds("context_menu_open_in_new_worktree")
            .is_some()
    );
    click(cx, "context_menu_rename_branch");
    assert_eq!(
        popover_kind(&view, cx),
        Some(PopoverKind::RenameBranchPrompt {
            repo_id,
            name: "feat/x".to_owned(),
            is_current_branch: false,
        })
    );
}

#[gpui::test]
fn worktree_removal_and_branch_actions_close_when_the_checkout_changes(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let initial = repo_with_feature_worktree(repo_id);
    let (view, cx) = open_view(cx, initial.clone(), repo_id);
    for kind in [
        remove_confirm(repo_id, Some("feat/x")),
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: FEATURE.into(),
                branch: Some("feat/x".to_owned()),
            },
        ),
    ] {
        let update = |cx: &mut gpui::VisualTestContext, repo| {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    push_test_state(view, app_state_with_repo(repo, repo_id), cx);
                })
            });
            redraw(cx);
        };
        update(cx, initial.clone());
        open_popover(&view, cx, kind.clone());
        assert_eq!(popover_kind(&view, cx), Some(kind));
        let mut next = initial.clone();
        next.worktrees = Loadable::Ready(Arc::new(vec![
            worktree(MAIN, Some("main")),
            worktree(FEATURE, Some("feat/y")),
        ]));
        next.worktrees_rev += 1;
        update(cx, next);
        assert!(
            popover_kind(&view, cx).is_none(),
            "feat/x is no longer checked out here"
        );
    }
}

#[gpui::test]
fn remove_worktree_offers_to_delete_its_branch(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (_view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    open_popover(&_view, cx, remove_confirm(repo_id, Some("feat/x")));

    assert!(
        cx.debug_bounds("worktree_remove_delete_branch").is_some(),
        "a worktree on a branch offers to delete it"
    );
}

#[gpui::test]
fn a_long_branch_name_does_not_squeeze_the_checkbox(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    // One unbreakable word wider than the dialog.
    let branch = "feature/a-branch-name-long-enough-that-it-does-not-fit-on-one-line-of-the-dialog";
    open_popover(&view, cx, remove_confirm(repo_id, Some(branch)));

    let row = cx
        .debug_bounds("worktree_remove_delete_branch")
        .expect("the checkbox row is drawn");
    let check = cx
        .debug_bounds("worktree_remove_delete_branch_box")
        .expect("the check box is drawn");
    let label = cx
        .debug_bounds("worktree_remove_delete_branch_label")
        .expect("the label is drawn");
    let side = cx.update(|_window, app| {
        crate::ui_scale::UiScale::from_percent(crate::ui_scale::current(app).percent).px(16.0)
    });
    assert_eq!(
        check.size,
        gpui::size(side, side),
        "the check box keeps its size next to a long label: {check:?}"
    );
    assert!(
        label.left() >= check.right() && label.right() <= row.right(),
        "the label takes the rest of the row, beside the box: {check:?} {label:?} {row:?}"
    );
}

#[gpui::test]
fn remove_worktree_without_a_branch_offers_no_checkbox(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    open_popover(&view, cx, remove_confirm(repo_id, None));

    assert!(cx.debug_bounds("worktree_remove_go").is_some());
    assert!(cx.debug_bounds("worktree_remove_delete_branch").is_none());
}

#[gpui::test]
fn remove_picker_names_the_worktree_branch(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(repo_id, WorktreePopoverKind::RemovePicker),
    );

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                worktree_picker::activate(
                    host,
                    repo_id,
                    true,
                    PathBuf::from(FEATURE),
                    None,
                    window,
                    cx,
                );
            });
        });
    });
    redraw(cx);

    assert_eq!(
        popover_kind(&view, cx),
        Some(remove_confirm(repo_id, Some("feat/x")))
    );
}

fn host_read<T>(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    read: impl FnOnce(&PopoverHost, &gpui::App) -> T,
) -> T {
    cx.update(|_window, app| read(view.read(app).popover_host.read(app), app))
}

/// `main` tracks `origin/main`, the remote's default; `feat/free` is checked out nowhere.
fn repo_with_default_branch(repo_id: RepoId) -> RepoState {
    let mut repo = repo_with_feature_worktree(repo_id);
    let target = CommitId(Arc::from("1111111111111111111111111111111111111111"));
    repo.branches = Loadable::Ready(Arc::new(vec![
        gitcomet_core::domain::Branch {
            name: "main".to_string(),
            target: target.clone(),
            upstream: Some(gitcomet_core::domain::Upstream {
                remote: "origin".to_string(),
                branch: "main".to_string(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
        gitcomet_core::domain::Branch {
            name: "feat/free".to_string(),
            target,
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
    ]));
    repo.remotes = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Remote {
        name: "origin".to_string(),
        url: None,
        default_branch: Some("main".to_string()),
    }]));
    repo
}

#[gpui::test]
fn worktree_menu_pushes_the_linked_branch_to_its_pending_upstream(cx: &mut gpui::TestAppContext) {
    push_linked_branch(cx, true);
}

#[gpui::test]
fn worktree_menu_confirms_destination_before_first_push(cx: &mut gpui::TestAppContext) {
    push_linked_branch(cx, false);
}

fn push_linked_branch(cx: &mut gpui::TestAppContext, tracked: bool) {
    use gitcomet_core::domain::{Branch, Upstream};

    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches).push(Branch {
        name: "feat/x".into(),
        target: CommitId("399f41d0000000000000000000000000000000aa".into()),
        upstream: tracked.then_some(Upstream {
            remote: "origin".into(),
            branch: "review/x".into(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    });
    repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
    let tracking = Arc::new(super::branch::TrackingRepo::new(repo.spec.workdir.clone()));
    let state = app_state_with_repo(repo.clone(), repo_id);
    let (view, cx) = open_view(cx, repo, repo_id);
    cx.update(|_, app| {
        let store = &view.read(app).store;
        store.replace_snapshot_for_test(state);
        store.insert_repo_for_test(repo_id, tracking.clone());
    });

    open_popover(
        &view,
        cx,
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: FEATURE.into(),
                branch: Some("feat/x".into()),
            },
        ),
    );
    click(cx, "context_menu_local_branch");
    click(cx, "context_menu_update_or_push_feat_x");
    click(cx, "context_menu_push_branch");
    if !tracked {
        assert!(matches!(
            popover_kind(&view, cx),
            Some(PopoverKind::PushSetUpstreamPrompt { .. })
        ));
        assert!(tracking.actions().is_empty());
        cx.update(|_, app| {
            let input = view
                .read(app)
                .popover_host
                .read(app)
                .push_upstream_branch_input
                .clone();
            assert_eq!(input.read(app).text().to_string(), "feat/x");
            input.update(app, |input, cx| input.set_text("review/x", cx));
        });
        click(cx, "push_upstream_go");
    }
    assert!(
        popover_kind(&view, cx).is_none(),
        "Push branch must be enabled"
    );
    super::branch::wait_until("the linked branch push", || !tracking.actions().is_empty());
    assert_eq!(
        tracking.actions(),
        ["push:feat/x:origin/review/x:399f41d0000000000000000000000000000000aa"]
    );
}

#[gpui::test]
fn integration_actions_cannot_switch_the_destination_branch_under_the_user(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let initial = repo_with_default_branch(repo_id);
    let (view, cx) = open_view(cx, initial.clone(), repo_id);
    let update = |cx: &mut gpui::VisualTestContext, repo| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, repo_id), cx);
            })
        });
        redraw(cx);
    };
    for kind in [
        PopoverKind::RebaseOntoConfirm {
            repo_id,
            onto: "refs/heads/feat/free".into(),
        },
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: FEATURE.into(),
                branch: Some("feat/x".to_owned()),
            },
        ),
        PopoverKind::BranchMenu {
            repo_id,
            target: BranchMenuTarget::local("feat/free"),
        },
    ] {
        update(cx, initial.clone());
        open_popover(&view, cx, kind.clone());
        update(cx, initial.clone());
        assert_eq!(popover_kind(&view, cx), Some(kind));
        let mut next = initial.clone();
        next.head_branch = Loadable::Ready("other".to_string());
        next.worktrees = Loadable::Ready(Arc::new(vec![
            worktree(MAIN, Some("other")),
            worktree(FEATURE, Some("feat/x")),
        ]));
        next.worktrees_rev += 1;
        update(cx, next);
        assert!(
            popover_kind(&view, cx).is_none(),
            "main is no longer the destination"
        );
    }
}

#[gpui::test]
fn a_rebase_confirmation_closes_when_its_local_target_is_pruned(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    let (view, cx) = open_view(cx, repo.clone(), repo_id);
    let prompt = PopoverKind::RebaseOntoConfirm {
        repo_id,
        onto: "refs/heads/feat/free".into(),
    };
    open_popover(&view, cx, prompt.clone());
    assert_eq!(popover_kind(&view, cx), Some(prompt));
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches).retain(|b| b.name != "feat/free");
    repo.branches_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx)
        });
    });
    redraw(cx);
    assert!(popover_kind(&view, cx).is_none());
}

/// Its entries were made for this pair and this checkout.
#[gpui::test]
fn a_drop_menu_closes_when_the_checkout_or_either_branch_goes(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let repo = repo_with_default_branch(repo_id);
    let (view, cx) = open_view(cx, repo.clone(), repo_id);
    let push = |cx: &mut gpui::VisualTestContext, repo: RepoState| {
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, repo_id), cx)
            })
        });
        redraw(cx);
    };
    let without = |name: &str| {
        let mut repo = repo.clone();
        let Loadable::Ready(branches) = &mut repo.branches else {
            unreachable!()
        };
        Arc::make_mut(branches).retain(|branch| branch.name != name);
        repo.branches_rev += 1;
        repo
    };
    let mut switched = repo.clone();
    switched.head_branch = Loadable::Ready("feat/free".to_string());
    switched.head_branch_rev += 1;
    let mut busy = repo.clone();
    busy.local_actions_in_flight = 1;
    let menu = PopoverKind::BranchDropMenu(BranchDrop {
        repo_id,
        source: BranchMenuTarget::local("feat/free"),
        target: BranchMenuTarget::local("main"),
    });
    for (next, stays) in [
        (busy, true),
        (switched, false),
        (without("feat/free"), false),
        (without("main"), false),
    ] {
        push(cx, repo.clone());
        open_popover(&view, cx, menu.clone());
        push(cx, next);
        assert_eq!(popover_kind(&view, cx).is_some(), stays);
    }
}

#[gpui::test]
fn an_open_remote_branch_menu_cannot_fall_back_to_a_different_ref_after_pruning(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    repo.remote_branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
        remote: "feat".into(),
        name: "free".into(),
        target: CommitId("2222222222222222222222222222222222222222".into()),
    }]));
    let (view, cx) = open_view(cx, repo.clone(), repo_id);
    let menu = PopoverKind::BranchMenu {
        repo_id,
        target: BranchMenuTarget::remote("feat", "free"),
    };
    open_popover(&view, cx, menu.clone());
    let merge = cx.debug_bounds("context_menu_merge").unwrap();
    cx.simulate_click(merge.center(), gpui::Modifiers::default());
    redraw(cx);
    assert!(
        cx.debug_bounds("context_menu_squash_into_current")
            .is_some()
    );
    repo.remote_branches = Loadable::Ready(Arc::new(vec![]));
    repo.remote_branches_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx);
        })
    });
    redraw(cx);
    assert!(
        popover_kind(&view, cx).is_none(),
        "the local feat/free must never take over the menu"
    );
    // A click can also arrive from the old frame just after the refresh.
    open_popover(&view, cx, menu);
    assert!(cx.debug_bounds("context_menu_merge").is_none());
    assert!(
        cx.debug_bounds("context_menu_squash_into_current")
            .is_none()
    );
}

#[gpui::test]
fn branch_and_tag_sources_share_a_label_but_keep_their_own_revision(cx: &mut gpui::TestAppContext) {
    use super::super::branch_picker::{RefRowsSpec, ref_nav_targets, source_label};
    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
        name: "main".into(),
        target: CommitId("2222222222222222222222222222222222222222".into()),
        created: None,
    }]));
    let (view, cx) = open_view(cx, repo, repo_id);
    let sources = host_read(&view, cx, |host, _| {
        ref_nav_targets(host, RefRowsSpec::source_ref(), "main")
    });
    assert_eq!(sources, ["refs/heads/main", "refs/tags/main"]);
    assert!(sources.iter().all(|target| source_label(target) == "main"));
    let branches = host_read(&view, cx, |host, _| {
        ref_nav_targets(host, RefRowsSpec::branches(false), "main")
    });
    assert_eq!(branches, ["main"]);
}

#[gpui::test]
fn add_worktree_creates_a_branch_from_the_default_branch_by_default(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt),
    );

    let (create, source) = host_read(&view, cx, |host, _| {
        (
            host.worktree_add_create_branch,
            host.worktree_ref_source_target.label(),
        )
    });
    assert!(create, "Create new branch starts ticked");
    assert_eq!(
        host_read(&view, cx, |host, app| host
            .worktree_path_input_text_for_tests(app)),
        sibling_folder("main-main"),
        "the suggested folder names the starting branch"
    );
    assert_eq!(source, "main", "the remote's default branch is preselected");
    assert!(cx.debug_bounds("worktree_add_new_branch").is_some());
    assert!(cx.debug_bounds("worktree_add_refused").is_none());

    click(cx, "worktree_add_create_branch");

    assert!(!host_read(&view, cx, |host, _| host.worktree_add_create_branch));
    assert!(
        cx.debug_bounds("worktree_add_new_branch").is_none(),
        "checking out a branch needs no new name"
    );
    assert!(cx.debug_bounds("worktree_add_refused").is_none());
    assert!(
        cx.debug_bounds("worktree_add_checked_out").is_some(),
        "main is checked out in this worktree already"
    );
    assert!(cx.debug_bounds("worktree_add_go").is_none());

    click(cx, "worktree_add_open");

    assert_eq!(
        popover_kind(&view, cx),
        None,
        "opening the worktree the dialog started in only closes it"
    );
}

/// Opens the branch's menu and picks "Open in new worktree".
fn open_branch_in_new_worktree(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    target: BranchMenuTarget,
) {
    let menu = PopoverKind::BranchMenu { repo_id, target };
    open_popover(view, cx, menu.clone());

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                let action = host
                    .context_menu_model(&menu, cx)
                    .expect("branch menu model")
                    .items
                    .into_iter()
                    .find_map(|item| match item {
                        ContextMenuItem::Entry { label, action, .. }
                            if label.as_ref() == "Open in new worktree" =>
                        {
                            Some(*action)
                        }
                        _ => None,
                    })
                    .expect("the branch menu offers a new worktree");
                host.context_menu_activate_action(action, window, cx);
            });
        });
    });
    redraw(cx);
}

#[gpui::test]
fn renaming_a_new_worktree_branch_preserves_the_selected_remote_start(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::services::WorktreeCheckout;

    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    // The local feat/free is at another commit.
    let tip = "2222222222222222222222222222222222222222";
    repo.remote_branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
        remote: "feat".into(),
        name: "free".into(),
        target: CommitId(tip.into()),
    }]));
    let (view, cx) = open_view(cx, repo, repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::remote("feat", "free"));
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                host.worktree_path_input.update(cx, |input, cx| {
                    input.set_text("/tmp/ws/next".to_owned(), cx);
                });
                assert_eq!(
                    host.worktree_add_request(repo_id, cx).unwrap().1,
                    WorktreeCheckout::TrackRemote {
                        name: "free".into(),
                        upstream: gitcomet_core::domain::Upstream {
                            remote: "feat".into(),
                            branch: "free".into()
                        },
                    }
                );
                host.worktree_new_branch_input.update(cx, |input, cx| {
                    input.set_text("renamed".to_owned(), cx);
                });
                assert_eq!(
                    host.worktree_add_request(repo_id, cx).unwrap().1,
                    WorktreeCheckout::NewBranch {
                        name: "renamed".into(),
                        start: Some(tip.into())
                    }
                );
                host.worktree_add_create_branch = false;
                assert_eq!(
                    host.worktree_add_request(repo_id, cx).unwrap().1,
                    WorktreeCheckout::Existing {
                        reference: tip.into()
                    }
                );
                host.handle_inline_branch_picker_select(
                    "refs/heads/feat/free".into(),
                    repo_id,
                    window,
                    cx,
                );
                assert_eq!(
                    host.worktree_add_request(repo_id, cx).unwrap().1,
                    WorktreeCheckout::Existing {
                        reference: "feat/free".into()
                    }
                );
            });
        });
    });
}

#[gpui::test]
fn branch_menu_opens_the_add_dialog_ready_to_name_a_new_branch(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/free"));

    assert_eq!(
        popover_kind(&view, cx),
        Some(PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::AddPrompt
        )),
        "the dialog stays open after the menu closes"
    );
    let (path, source, create, open_after) = host_read(&view, cx, |host, app| {
        (
            host.worktree_path_input_text_for_tests(app),
            host.worktree_ref_source_target.label(),
            host.worktree_add_create_branch,
            host.worktree_add_open_after,
        )
    });
    assert_eq!(
        path,
        sibling_folder("main-feat-free"),
        "the suggested folder flattens the selected branch"
    );
    assert_eq!(source, "feat/free");
    assert!(create);
    cx.update(|window, app| {
        let host = view.read(app).popover_host.read(app);
        assert!(
            host.worktree_new_branch_input
                .read(app)
                .focus_handle()
                .is_focused(window)
        );
    });
    let name = cx.debug_bounds("worktree_add_new_branch").unwrap();
    let folder = cx.debug_bounds("worktree_browse").unwrap();
    assert!(name.bottom() <= folder.top());
    assert!(open_after, "the new worktree opens once git creates it");
    assert!(cx.debug_bounds("worktree_add_refused").is_none());
}

#[gpui::test]
fn worktree_add_explains_the_blocking_field_as_inputs_change(cx: &mut gpui::TestAppContext) {
    use crate::kit::test_support::hover_tooltip;
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/free"));
    let (name, folder) = host_read(&view, cx, |host, _| {
        (
            host.worktree_new_branch_input.clone(),
            host.worktree_path_input.clone(),
        )
    });
    let set = |cx: &mut gpui::VisualTestContext,
               input: &gpui::Entity<components::TextInput>,
               value: &'static str| {
        cx.simulate_mouse_move(gpui::Point::default(), None, gpui::Modifiers::default());
        cx.update(|_, app| input.update(app, |input, cx| input.set_text(value, cx)));
        cx.run_until_parked();
        redraw(cx);
    };
    set(cx, &folder, "/tmp/my-checkout");
    assert_eq!(
        hover_tooltip(cx, "worktree_add_go").as_deref(),
        Some("Enter a new branch name.")
    );
    set(cx, &name, "main");
    assert_eq!(
        hover_tooltip(cx, "worktree_add_go").as_deref(),
        Some("Branch 'main' already exists")
    );
    set(cx, &name, "feature/new");
    set(cx, &folder, MAIN);
    assert_eq!(
        hover_tooltip(cx, "worktree_add_go").as_deref(),
        Some("Choose a folder that is not already a worktree.")
    );
    set(cx, &folder, "/tmp/new-worktree");
    assert_eq!(hover_tooltip(cx, "worktree_add_go"), None);
}

#[gpui::test]
fn worktree_folder_tracks_the_effective_branch_until_edited(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/free"));
    let (name, folder) = host_read(&view, cx, |host, _| {
        (
            host.worktree_new_branch_input.clone(),
            host.worktree_path_input.clone(),
        )
    });
    let path =
        |cx: &mut gpui::VisualTestContext| cx.update(|_, app| folder.read(app).text().to_owned());
    let set = |cx: &mut gpui::VisualTestContext,
               input: &gpui::Entity<components::TextInput>,
               value: &'static str| {
        cx.update(|_, app| input.update(app, |input, cx| input.set_text(value, cx)));
        redraw(cx);
    };
    let select = |cx: &mut gpui::VisualTestContext, reference: &str| {
        cx.update(|window, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| {
                host.handle_inline_branch_picker_select(reference.into(), repo_id, window, cx)
            });
        });
        redraw(cx);
    };

    set(cx, &name, "fix/session");
    assert_eq!(path(cx), sibling_folder("main-fix-session"));
    click(cx, "worktree_add_create_branch");
    assert_eq!(path(cx), sibling_folder("main-feat-free"));
    select(cx, "refs/heads/main");
    assert_eq!(path(cx), sibling_folder("main-main"));
    click(cx, "worktree_add_create_branch");
    assert_eq!(path(cx), sibling_folder("main-fix-session"));
    set(cx, &name, "");
    select(cx, "refs/heads/main");
    assert!(cx.update(|window, app| name.read(app).focus_handle().is_focused(window)));
    assert_eq!(path(cx), sibling_folder("main-main"));

    set(cx, &folder, "/custom/path");
    set(cx, &name, "fix/custom");
    assert_eq!(path(cx), "/custom/path");
    click(cx, "worktree_add_create_branch");
    select(cx, "refs/heads/feat/free");
    assert_eq!(path(cx), "/custom/path");
    set(cx, &folder, "");
    click(cx, "worktree_add_create_branch");
    set(cx, &name, "third");
    select(cx, "refs/heads/main");
    assert!(cx.update(|window, app| folder.read(app).focus_handle().is_focused(window)));
    assert_eq!(path(cx), "");

    click(cx, "worktree_add_cancel");
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/free"));
    assert_eq!(path(cx), sibling_folder("main-feat-free"));
    set(cx, &name, "again");
    assert_eq!(path(cx), sibling_folder("main-again"));
}

#[gpui::test]
fn browse_overrides_the_worktree_suggestion_only_after_choosing_a_path(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/free"));
    let name = host_read(&view, cx, |host, _| host.worktree_new_branch_input.clone());
    browse_start(cx, "worktree_browse");
    cx.update(|_, app| name.update(app, |input, cx| input.set_text("next", cx)));
    let chosen = sibling_folder("main-next");
    assert_eq!(
        host_read(&view, cx, |host, app| host
            .worktree_path_input_text_for_tests(app)),
        chosen
    );
    click(cx, "worktree_browse");
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from(&chosen)]));
    cx.run_until_parked();
    redraw(cx);
    cx.update(|_, app| name.update(app, |input, cx| input.set_text("last", cx)));
    assert_eq!(
        host_read(&view, cx, |host, app| host
            .worktree_path_input_text_for_tests(app)),
        chosen
    );
}

#[gpui::test]
fn a_branch_checked_out_elsewhere_gets_a_new_branch_or_opens_its_worktree(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_default_branch(repo_id), repo_id);
    open_branch_in_new_worktree(&view, cx, repo_id, BranchMenuTarget::local("feat/x"));

    assert_eq!(
        popover_kind(&view, cx),
        Some(PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::AddPrompt
        ))
    );
    let (source, create) = host_read(&view, cx, |host, _| {
        (
            host.worktree_ref_source_target.label(),
            host.worktree_add_create_branch,
        )
    });
    assert_eq!(source, "feat/x");
    assert!(create, "git refuses to check feat/x out a second time");
    assert!(cx.debug_bounds("worktree_add_checked_out").is_none());
    assert!(cx.debug_bounds("worktree_add_go").is_some());

    click(cx, "worktree_add_create_branch");

    assert!(
        cx.debug_bounds("worktree_add_checked_out").is_some(),
        "unticked, the dialog says where feat/x is checked out"
    );
    assert!(cx.debug_bounds("worktree_add_open").is_some());
    assert!(cx.debug_bounds("worktree_add_go").is_none());
    assert!(cx.debug_bounds("worktree_add_refused").is_none());
}

#[gpui::test]
fn checking_out_a_remote_ref_says_the_worktree_starts_detached(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let mut repo = repo_with_default_branch(repo_id);
    // No local branch carries origin/main, so the dialog starts from the remote ref.
    repo.branches = Loadable::Ready(Arc::new(Vec::new()));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::RemoteBranch {
        remote: "origin".to_string(),
        name: "main".to_string(),
        target: CommitId(Arc::from("1111111111111111111111111111111111111111")),
    }]));
    let (view, cx) = open_view(cx, repo, repo_id);
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt),
    );
    assert_eq!(
        host_read(&view, cx, |host, _| host.worktree_ref_source_target.label()),
        "origin/main"
    );
    assert!(
        cx.debug_bounds("worktree_add_detached").is_none(),
        "a new branch from origin/main is not detached"
    );

    click(cx, "worktree_add_create_branch");

    assert!(
        cx.debug_bounds("worktree_add_detached").is_some(),
        "git checks a remote ref out detached"
    );
}

/// Clicks `selector` and returns the folder the dialog it opens starts in.
fn browse_start(cx: &mut gpui::VisualTestContext, selector: &'static str) -> Option<PathBuf> {
    click(cx, selector);
    assert!(cx.did_prompt_for_paths(), "{selector} opens a dialog");
    let mut directory = None;
    cx.simulate_path_prompt_response(|options| {
        directory = options.directory.clone();
        None
    });
    redraw(cx);
    directory
}

#[gpui::test]
fn browse_opens_at_the_typed_worktree_folder_when_it_exists(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let dir = tempfile::tempdir().expect("temp dir");
    let workdir = dir.path().to_path_buf();
    let (view, cx) = open_view(cx, opening_repo_state(repo_id, &workdir), repo_id);
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt),
    );

    assert_eq!(
        browse_start(cx, "worktree_browse"),
        Some(workdir.clone()),
        "the prefilled folder exists"
    );

    let missing = workdir.join("missing");
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.worktree_path_input.update(cx, |input, cx| {
                    input.set_text(missing.display().to_string(), cx);
                });
            });
        });
    });
    assert_eq!(
        browse_start(cx, "worktree_browse"),
        None,
        "a missing folder keeps the platform default"
    );
}

fn force_removal_prompt(
    generation: u64,
    repo_id: RepoId,
    path: &str,
) -> gitcomet_state::model::ForceRemoveWorktreePrompt {
    gitcomet_state::model::ForceRemoveWorktreePrompt {
        generation,
        repo_id,
        path: PathBuf::from(path),
        delete_branch: None,
        blocker: gitcomet_core::error::WorktreeRemovalBlocker::Changes,
    }
}

/// Shows the view `repo` with these refused removals.
fn show_force_removals(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: RepoState,
    prompts: Vec<gitcomet_state::model::ForceRemoveWorktreePrompt>,
) {
    let state = Arc::new(gitcomet_state::model::AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        force_remove_worktree_prompts: prompts,
        ..gitcomet_state::model::AppState::test_default()
    });
    cx.update(|_window, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
    redraw(cx);
}

/// The refused removals the toast stack shows, in order.
fn force_removal_toasts(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<crate::view::toast_host::ForceRemoveWorktreeToast> {
    use crate::view::toast_host::PromptToast;
    cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .prompts_for_tests()
            .iter()
            .filter_map(|prompt| match prompt {
                PromptToast::ForceRemoveWorktree(toast) => Some(toast.clone()),
                _ => None,
            })
            .collect()
    })
}

fn force_removal_bounds(
    cx: &mut gpui::VisualTestContext,
    part: &str,
    generation: u64,
) -> Bounds<Pixels> {
    let selector = format!("force_remove_worktree_{part}_{generation}");
    cx.debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector} must be drawn"))
}

fn click_force_removal(cx: &mut gpui::VisualTestContext, button: &str, generation: u64) {
    click(
        cx,
        format!("force_remove_worktree_{button}_{generation}").leak(),
    );
}

#[gpui::test]
fn force_removal_toast_keeps_its_buttons_inside_the_card(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    let prompt = gitcomet_state::model::ForceRemoveWorktreePrompt {
        delete_branch: Some("feat/x".to_string()),
        blocker: gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
        ..force_removal_prompt(1, repo_id, FEATURE)
    };
    show_force_removals(&view, cx, repo_with_feature_worktree(repo_id), vec![prompt]);

    let card = force_removal_bounds(cx, "toast", 1);
    for button in ["go", "cancel"] {
        let bounds = force_removal_bounds(cx, button, 1);
        assert!(
            card.left() <= bounds.left()
                && bounds.right() <= card.right()
                && card.top() <= bounds.top()
                && bounds.bottom() <= card.bottom(),
            "{button} stays within the card: {bounds:?} in {card:?}"
        );
    }
}

#[test]
fn branch_offers_for_identically_named_repositories_show_different_paths() {
    use crate::view::toast_host::PromptToast;
    let mut state = gitcomet_state::model::AppState::test_default();
    for (id, path) in [(1, "/one/project"), (2, "/two/project")] {
        let mut repo = repo_with_feature_worktree(RepoId(id));
        repo.spec.workdir = path.into();
        state.repos.push(repo);
        state
            .force_delete_branch_prompts
            .push(gitcomet_state::model::ForceDeleteBranchPrompt {
                generation: id,
                repo_id: RepoId(id),
                name: "feature".into(),
            });
    }
    let offers = crate::view::prompt_toasts::force_offer_toasts(&state)
        .filter_map(|toast| match toast {
            PromptToast::ForceDeleteBranch(branch) => Some(branch.lead()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(offers.len(), 2);
    for (offer, repo) in offers.iter().zip(&state.repos) {
        assert!(
            offer.contains(
                crate::view::path_display::home_relative_display(&repo.spec.workdir).as_ref()
            ),
            "{offer}"
        );
    }
}

/// The toast shows over any tab, so it says what it removes and from where.
#[gpui::test]
fn force_offer_toasts_name_their_target_and_repository(cx: &mut gpui::TestAppContext) {
    use crate::view::toast_host::PromptToast;
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    let state = Arc::new(gitcomet_state::model::AppState {
        repos: vec![repo_with_feature_worktree(repo_id)],
        active_repo: Some(repo_id),
        force_delete_branch_prompts: vec![gitcomet_state::model::ForceDeleteBranchPrompt {
            generation: 4,
            repo_id,
            name: "feat/unmerged".to_string(),
        }],
        force_remove_worktree_prompts: vec![force_removal_prompt(7, repo_id, FEATURE)],
        ..gitcomet_state::model::AppState::test_default()
    });
    cx.update(|_window, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
    redraw(cx);

    let prompts = cx.update(|_window, app| {
        view.read(app)
            .toast_host
            .read(app)
            .prompts_for_tests()
            .to_vec()
    });
    let [
        PromptToast::ForceDeleteBranch(branch),
        PromptToast::ForceRemoveWorktree(removal),
    ] = prompts.as_slice()
    else {
        panic!("one toast per offer: {prompts:?}");
    };
    assert_eq!(
        branch.lead(),
        "Git did not delete \u{201c}feat/unmerged\u{201d} in main: it is not fully merged. \
         Deleting it anyway can lose its commits."
    );
    assert_eq!(branch.command(), "git branch -D feat/unmerged");
    assert_eq!(
        removal.lead(),
        "Git did not remove this worktree of main: it has modified or untracked files, \
         which are lost if you delete it anyway."
    );
    assert_eq!(removal.shown_path(), FEATURE);
    assert_eq!(
        removal.command(),
        format!("git worktree remove --force {FEATURE}")
    );
    assert!(cx.debug_bounds("force_delete_branch_toast_4").is_some());
    assert!(cx.debug_bounds("force_remove_worktree_toast_7").is_some());
}

#[test]
fn force_offer_commands_keep_each_target_in_one_argument() {
    use crate::view::toast_host::{ForceDeleteBranchToast, ForceRemoveWorktreeToast};
    let path = "/work/John's project/checkout ";
    let removal = ForceRemoveWorktreeToast {
        prompt: force_removal_prompt(1, RepoId(1), path),
        repository: "project".into(),
        status_is_stale: false,
    };
    assert_eq!(
        shlex::split(&removal.command()).unwrap(),
        ["git", "worktree", "remove", "--force", path]
    );
    let name = "topic/it's-good";
    let branch = ForceDeleteBranchToast {
        prompt: gitcomet_state::model::ForceDeleteBranchPrompt {
            generation: 1,
            repo_id: RepoId(1),
            name: name.into(),
        },
        repository: "project".into(),
    };
    assert_eq!(
        shlex::split(&branch.command()).unwrap(),
        ["git", "branch", "-D", name]
    );
}

/// Each refusal says what Git refused, why, and what forcing it loses, under
/// a title and a button that name the same action.
#[test]
fn force_removal_toast_words_every_refusal() {
    use crate::view::toast_host::{ForceRemoveWorktreeToast, PromptToast};
    use gitcomet_core::error::WorktreeRemovalBlocker;
    let toast = |blocker, delete_branch: Option<&str>| ForceRemoveWorktreeToast {
        prompt: gitcomet_state::model::ForceRemoveWorktreePrompt {
            delete_branch: delete_branch.map(str::to_string),
            blocker,
            ..force_removal_prompt(1, RepoId(1), FEATURE)
        },
        repository: "main".into(),
        status_is_stale: false,
    };
    assert_eq!(PromptToast::FORCE_CONFIRM_LABEL, "Delete anyway");

    let changes = toast(WorktreeRemovalBlocker::Changes, None);
    assert_eq!(changes.title(), "Delete worktree anyway?");
    assert_eq!(
        changes.lead(),
        "Git did not remove this worktree of main: it has modified or untracked files, \
         which are lost if you delete it anyway."
    );

    let submodules = toast(WorktreeRemovalBlocker::Submodules, None);
    assert_eq!(submodules.title(), "Delete worktree anyway?");
    assert_eq!(
        submodules.lead(),
        "Git did not remove this worktree of main: it has initialized submodules. \
         Deleting it anyway loses its uncommitted changes and any submodule commits \
         that exist only in it."
    );

    let with_branch = toast(WorktreeRemovalBlocker::Changes, Some("feat/x"));
    assert_eq!(with_branch.title(), "Delete worktree and branch anyway?");
    assert_eq!(
        with_branch.lead(),
        "Git did not remove this worktree of main: it has modified or untracked files, \
         which are lost if you delete it anyway. Git then tries to delete the local \
         branch \u{201c}feat/x\u{201d} without forcing it."
    );
}

const LONG_WORKTREE: &str = "/tmp/ws/a-rather-long-directory-name-for-linked-worktrees/\
                             customer-portal-redesign-2026-q4/checkout";

/// A deep worktree path made the card three lines taller: the path and the
/// command each wrapped. Both are one cut line now, with the whole text a
/// hover away.
#[gpui::test]
fn force_removal_toast_cuts_its_path_and_command_to_one_line(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    let prompt = force_removal_prompt(1, repo_id, LONG_WORKTREE);
    show_force_removals(&view, cx, repo_with_feature_worktree(repo_id), vec![prompt]);

    let card = force_removal_bounds(cx, "toast", 1);
    let path = force_removal_bounds(cx, "path", 1);
    let command = force_removal_bounds(cx, "command", 1);
    for (name, line) in [("path", path), ("command", command)] {
        assert!(
            card.left() <= line.left() && line.right() <= card.right(),
            "the {name} stays within the card: {line:?} in {card:?}"
        );
    }
    assert_eq!(
        path.size.height, command.size.height,
        "the path and the command are one line each"
    );
    for (line, full) in [
        (path, LONG_WORKTREE.to_string()),
        (
            command,
            format!("git worktree remove --force {LONG_WORKTREE}"),
        ),
    ] {
        cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::default());
        assert_eq!(
            crate::view::test_support::tooltip_text(cx, &view).as_deref(),
            Some(full.as_str()),
            "hovering a cut line shows all of it"
        );
    }
}

/// The toast stack occludes the root's pointer tracking, so a cut line's
/// tooltip opened wherever the pointer had last been outside the stack: the
/// window's top-left corner in a fresh window.
#[gpui::test]
fn force_offer_tooltip_opens_at_the_hovered_line(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    let prompt = force_removal_prompt(1, repo_id, LONG_WORKTREE);
    show_force_removals(&view, cx, repo_with_feature_worktree(repo_id), vec![prompt]);
    let tooltip_host = cx.update(|_window, app| view.read(app).tooltip_host_for_test());
    cx.update(|_window, app| {
        tooltip_host.update(app, |host, cx| {
            host.on_mouse_moved(gpui::point(px(4.0), px(4.0)), cx);
        });
    });

    let line = force_removal_bounds(cx, "command", 1).center();
    cx.simulate_mouse_move(line, None, gpui::Modifiers::default());
    cx.run_until_parked();
    redraw(cx);
    let (anchor, text) = cx.update(|_window, app| {
        let host = tooltip_host.read(app);
        (host.anchor_for_test(), host.tooltip_text_for_test())
    });
    assert_eq!(
        text.as_deref(),
        Some(format!("git worktree remove --force {LONG_WORKTREE}").as_str())
    );
    assert_eq!(anchor, line, "the tooltip opens at the pointer");
}

/// Five refused removals in a window too short for them.
fn show_overflowing_force_removals(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    Bounds<Pixels>,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    cx.simulate_resize(gpui::size(px(900.0), px(520.0)));
    redraw(cx);
    let prompts = (1..=5)
        .map(|n| force_removal_prompt(n, repo_id, &format!("/tmp/ws/linked-{n}")))
        .collect();
    show_force_removals(&view, cx, repo_with_feature_worktree(repo_id), prompts);
    // The gutter follows the overflow the first frame measured.
    redraw(cx);
    let viewport = cx
        .debug_bounds("force_offer_toasts")
        .expect("the force offers are drawn");
    let overflow = cx.update(|_window, app| {
        let host = view.read(app).toast_host.read(app);
        host.offer_scroll_for_tests().max_offset().y
    });
    assert!(
        overflow > px(0.0),
        "five toasts must not fit, or nothing is proven"
    );
    (view, cx, viewport)
}

fn force_offer_buttons_in_view(
    cx: &mut gpui::VisualTestContext,
    kind: &str,
    generation: u64,
) -> bool {
    let viewport = cx
        .debug_bounds("force_offer_toasts")
        .expect("the force offers are drawn");
    ["go", "cancel"].iter().all(|button| {
        let selector = format!("force_{kind}_{button}_{generation}");
        let bounds = cx
            .debug_bounds(selector.clone().leak())
            .unwrap_or_else(|| panic!("{selector} must be drawn"));
        viewport.top() <= bounds.top() && bounds.bottom() <= viewport.bottom()
    })
}

/// The stack used to grow to the window's top edge, over the title bar, the
/// repository tabs and the action bar.
#[gpui::test]
fn overflowing_force_offers_stay_below_the_title_and_action_bars(cx: &mut gpui::TestAppContext) {
    let (_view, cx, viewport) = show_overflowing_force_removals(cx);
    let action_bar = cx
        .debug_bounds("action_bar")
        .expect("the action bar is drawn");
    assert!(
        action_bar.bottom() > px(0.0)
            && action_bar.bottom() <= viewport.top()
            && viewport.bottom() <= px(520.0),
        "the offers scroll between the action bar and the window's bottom edge: \
         {viewport:?} under {action_bar:?}"
    );
}

/// Nothing showed that the stack scrolls, or where in it the view is.
#[gpui::test]
fn overflowing_force_offers_show_a_scrollbar_beside_the_cards(cx: &mut gpui::TestAppContext) {
    let (view, cx, viewport) = show_overflowing_force_removals(cx);
    let scrollbar = cx
        .debug_bounds("force_offer_scrollbar")
        .expect("the scrollbar is drawn");
    assert_eq!(
        (scrollbar.top(), scrollbar.bottom(), scrollbar.right()),
        (viewport.top(), viewport.bottom(), viewport.right()),
        "the scrollbar runs down the scroll area's right edge"
    );
    let card = force_removal_bounds(cx, "toast", 5);
    assert!(
        card.right() <= scrollbar.left(),
        "the cards leave the scrollbar its gutter: {card:?} {scrollbar:?}"
    );
    let has_thumb = cx.update(|_window, app| {
        let host = view.read(app).toast_host.read(app);
        components::Scrollbar::thumb_visible_for_test(
            host.offer_scroll_for_tests(),
            viewport.size.height,
        )
    });
    assert!(has_thumb, "an overflowing stack has a thumb to drag");
}

/// A refusal that arrived below or above the part in view went unseen.
#[gpui::test]
fn a_new_force_offer_scrolls_into_view(cx: &mut gpui::TestAppContext) {
    let (view, cx, _viewport) = show_overflowing_force_removals(cx);
    assert!(
        force_offer_buttons_in_view(cx, "remove_worktree", 5),
        "the last offer added is in view"
    );
    assert!(
        !force_offer_buttons_in_view(cx, "remove_worktree", 1),
        "the first is scrolled out, or nothing is proven"
    );

    // A refused branch delete joins the stack at its top.
    let repo_id = RepoId(1);
    let state = Arc::new(gitcomet_state::model::AppState {
        active_repo: Some(repo_id),
        repos: vec![repo_with_feature_worktree(repo_id)],
        force_delete_branch_prompts: vec![gitcomet_state::model::ForceDeleteBranchPrompt {
            generation: 9,
            repo_id,
            name: "feat/unmerged".to_string(),
        }],
        force_remove_worktree_prompts: (1..=5)
            .map(|n| force_removal_prompt(n, repo_id, &format!("/tmp/ws/linked-{n}")))
            .collect(),
        ..gitcomet_state::model::AppState::test_default()
    });
    cx.update(|_window, app| view.update(app, |this, cx| push_test_state(this, state, cx)));
    redraw(cx);
    assert!(
        force_offer_buttons_in_view(cx, "delete_branch", 9),
        "the new offer is in view"
    );
}

/// The scan that would say what a forced removal destroys has not landed.
/// The view is shown a stale scan while the store keeps the real offer, so a
/// click that got through would force the removal there.
#[gpui::test]
fn a_stale_worktree_status_disables_delete_anyway(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) =
        open_store_view(cx, "worktree-force-remove-stale");
    repo.block_worktree_removal(gitcomet_core::error::WorktreeRemovalBlocker::Changes);
    let linked = linked_worktree(&repo, &workdir, "feature");
    let removal = format!("remove:{}", linked.display());
    request_removal(&view, cx, repo_id, &linked, false);
    settle(&view, cx, &store, &repo, &removal, 1);
    let offer = force_removal_offer(&view, cx).expect("the refusal offers to force the removal");
    let forced = || {
        repo.actions()
            .iter()
            .any(|done| done.starts_with("force-remove:"))
    };

    let mut stale = (*store.snapshot()).clone();
    let shown = stale
        .repos
        .iter_mut()
        .find(|repo| repo.id == repo_id)
        .expect("the repository is open");
    shown.worktree_dirty = Loadable::Ready(Arc::new(vec![
        gitcomet_core::domain::WorktreeDirtySummary {
            path: linked.clone(),
            modified: 1,
            ..Default::default()
        },
    ]));
    Arc::make_mut(&mut shown.worktree_status_unknown).insert(linked.clone());
    cx.update(|_window, app| {
        view.update(app, |this, cx| push_test_state(this, Arc::new(stale), cx))
    });
    redraw(cx);
    let is_stale = |cx: &mut gpui::VisualTestContext| {
        force_removal_toasts(&view, cx)
            .iter()
            .map(|toast| toast.status_is_stale)
            .collect::<Vec<_>>()
    };
    assert_eq!(is_stale(cx), [true]);

    click_force_removal(cx, "go", offer.generation);
    store
        .barrier_for_test()
        .recv()
        .expect("the store handled what the click sent");
    assert_eq!(
        store.snapshot().force_remove_worktree_prompts,
        std::slice::from_ref(&offer)
    );
    assert!(!forced(), "a disabled button forces nothing");

    // A fresh scan enables it again.
    settle(&view, cx, &store, &repo, &removal, 1);
    assert_eq!(is_stale(cx), [false]);
    click_force_removal(cx, "go", offer.generation);
    super::branch::wait_until("the forced removal", forced);
}

/// Six refused removals are taller than a small window: the offers scroll,
/// every one can be brought into view and answered, and the prompt git is
/// waiting on stays in view below them without scrolling.
#[gpui::test]
fn six_force_removals_in_a_small_window_scroll_to_every_action(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) =
        open_store_view(cx, "worktree-force-remove-six");
    let window_size = gpui::size(px(900.0), px(520.0));
    cx.simulate_resize(window_size);
    repo.block_worktree_removal(gitcomet_core::error::WorktreeRemovalBlocker::Changes);
    let linked = (1..=6)
        .map(|n| {
            let path = workdir.join(format!("linked-{n}"));
            std::fs::create_dir_all(&path).expect("create linked worktree directory");
            let mut tree = worktree("linked", None);
            tree.path = gitcomet_core::path_utils::canonicalize_or_original(path);
            tree
        })
        .collect::<Vec<_>>();
    repo.set_worktrees(linked.clone());
    for tree in &linked {
        store.dispatch(Msg::RemoveWorktree {
            repo_id,
            path: tree.path.clone(),
            delete_branch: None,
        });
    }
    let offered = || {
        store
            .snapshot()
            .force_remove_worktree_prompts
            .iter()
            .map(|prompt| prompt.generation)
            .collect::<Vec<_>>()
    };
    super::branch::wait_until("six refusals", || offered().len() == 6);
    // The view also shows a passphrase prompt; the store keeps the offers.
    let mut shown = (*store.snapshot()).clone();
    shown.auth_prompt = Some(gitcomet_state::model::AuthPromptState {
        generation: 1,
        challenge: None,
        status: gitcomet_state::model::AuthPromptStatus::AwaitingInput,
        kind: gitcomet_state::model::AuthPromptKind::Passphrase,
        output: Some("Enter passphrase for key '/home/me/.ssh/id_ed25519':".to_string()),
        operation: gitcomet_state::model::AuthRetryOperation::Clone {
            request: gitcomet_state::model::CloneRequest {
                url: "git@example.com:repo.git".to_string(),
                dest: PathBuf::from("/tmp/repo"),
                options: Default::default(),
            },
        },
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| push_test_state(this, Arc::new(shown), cx))
    });
    redraw(cx);
    let generations = offered();
    assert_eq!(
        force_removal_toasts(&view, cx)
            .iter()
            .map(|toast| toast.prompt.generation)
            .collect::<Vec<_>>(),
        generations,
        "one toast per refused removal"
    );

    let viewport = cx
        .debug_bounds("force_offer_toasts")
        .expect("the force offers are drawn");
    let auth = cx
        .debug_bounds("auth_prompt_toast")
        .expect("the passphrase prompt is drawn");
    assert!(
        px(0.0) <= viewport.top()
            && viewport.bottom() <= auth.top()
            && auth.bottom() <= window_size.height,
        "the offers scroll above the passphrase prompt, all inside the window: \
         {viewport:?} {auth:?}"
    );
    let confirm = cx
        .debug_bounds("auth_prompt_confirm")
        .expect("the passphrase prompt's button is drawn");
    assert!(
        auth.top() <= confirm.top() && confirm.bottom() <= auth.bottom(),
        "its button is in view without scrolling: {confirm:?} in {auth:?}"
    );
    let visible = |cx: &mut gpui::VisualTestContext, generation: u64| {
        ["go", "cancel"].iter().all(|button| {
            let bounds = force_removal_bounds(cx, button, generation);
            viewport.top() <= bounds.top() && bounds.bottom() <= viewport.bottom()
        })
    };
    let hidden = generations
        .iter()
        .filter(|generation| !visible(cx, **generation))
        .count();
    assert!(hidden > 0, "six toasts must not fit, or nothing is proven");

    // The view keeps showing all six; the store answers one per click.
    let mut left = generations.clone();
    for generation in generations.into_iter().rev() {
        let button = force_removal_bounds(cx, "cancel", generation);
        let delta = if button.bottom() > viewport.bottom() {
            viewport.bottom() - button.bottom() - px(8.0)
        } else if button.top() < viewport.top() {
            viewport.top() - button.top() + px(8.0)
        } else {
            px(0.0)
        };
        cx.simulate_mouse_move(viewport.center(), None, gpui::Modifiers::default());
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: viewport.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), delta)),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        redraw(cx);
        assert!(
            visible(cx, generation),
            "offer {generation} scrolls into view"
        );
        click_force_removal(cx, "cancel", generation);
        left.retain(|other| *other != generation);
        super::branch::wait_until("the clicked offer to be answered", || {
            offered().len() == left.len()
        });
        assert_eq!(offered(), left, "only the clicked offer is answered");
    }
}

// Driven through the real store: the remove dialog dispatches, the tracked
// repository refuses or removes, and the view shows what the store decided.

fn open_store_view<'a>(
    cx: &'a mut gpui::TestAppContext,
    label: &str,
) -> (
    gpui::Entity<GitCometView>,
    &'a mut gpui::VisualTestContext,
    gitcomet_state::store::AppStore,
    Arc<super::branch::TrackingRepo>,
    RepoId,
    PathBuf,
) {
    let (store, events, repo, workdir) = super::branch::create_tracking_store(label);
    let repo_id = store
        .snapshot()
        .active_repo
        .expect("tracked repo is active");
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    (view, cx, store, repo, repo_id, workdir)
}

/// Waits until the repository ran `action` for the `times`th time and the
/// store finished the worktree command, then shows the result in the view.
fn settle(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    store: &gitcomet_state::store::AppStore,
    repo: &super::branch::TrackingRepo,
    action: &str,
    times: usize,
) {
    super::branch::wait_until(action, || {
        repo.actions().iter().filter(|done| *done == action).count() >= times
            && store
                .snapshot()
                .repos
                .iter()
                .all(|repo| repo.worktrees_in_flight == 0)
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::sync_store_snapshot(this, cx)
        });
    });
    redraw(cx);
}

fn linked_worktree(repo: &super::branch::TrackingRepo, workdir: &Path, name: &str) -> PathBuf {
    let path = workdir.join(name);
    std::fs::create_dir_all(&path).expect("create linked worktree directory");
    let path = gitcomet_core::path_utils::canonicalize_or_original(path);
    let mut linked = worktree("feature", Some("feat/x"));
    linked.path = path.clone();
    repo.set_worktrees(vec![linked]);
    path
}

fn request_removal(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    path: &Path,
    delete_branch: bool,
) {
    open_popover(
        view,
        cx,
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::RemoveConfirm {
                path: path.to_path_buf(),
                branch: Some("feat/x".to_string()),
            },
        ),
    );
    if delete_branch {
        click(cx, "worktree_remove_delete_branch");
    }
    click(cx, "worktree_remove_go");
}

/// The one refused removal offered as a toast, if any.
fn force_removal_offer(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<gitcomet_state::model::ForceRemoveWorktreePrompt> {
    let toasts = force_removal_toasts(view, cx);
    assert!(toasts.len() <= 1, "{toasts:?}");
    let offer = toasts.into_iter().next()?.prompt;
    force_removal_bounds(cx, "toast", offer.generation);
    Some(offer)
}

fn error_toast_count(view: &gpui::Entity<GitCometView>, cx: &mut gpui::VisualTestContext) -> usize {
    cx.update(|_window, app| view.read(app).toast_host.read(app).error_notices().len())
}

fn force_removal_after_submodule_refusal(cx: &mut gpui::TestAppContext, label: &str, name: &str) {
    let (view, cx, store, repo, repo_id, workdir) = open_store_view(cx, label);
    repo.block_worktree_removal(gitcomet_core::error::WorktreeRemovalBlocker::Submodules);
    let linked = linked_worktree(&repo, &workdir, name);

    request_removal(&view, cx, repo_id, &linked, true);
    settle(
        &view,
        cx,
        &store,
        &repo,
        &format!("remove:{}", linked.display()),
        1,
    );

    let offer = force_removal_offer(&view, cx).expect("the refusal offers to force the removal");
    assert_eq!(
        (&offer.path, offer.delete_branch.as_deref()),
        (&linked, Some("feat/x")),
        "the offer is for the worktree and branch the user chose"
    );
    assert_eq!(popover_kind(&view, cx), None, "the offer opens no dialog");
    assert_eq!(
        error_toast_count(&view, cx),
        0,
        "the prompt replaces the error"
    );

    click_force_removal(cx, "go", offer.generation);
    settle(
        &view,
        cx,
        &store,
        &repo,
        &format!("force-remove:{}", linked.display()),
        1,
    );
    super::branch::wait_until("the ticked branch to be deleted", || {
        repo.actions()
            .iter()
            .any(|done| done == "delete-branch:feat/x")
    });
}

#[gpui::test]
fn submodule_refusal_offers_to_force_remove_the_worktree(cx: &mut gpui::TestAppContext) {
    force_removal_after_submodule_refusal(cx, "worktree-force-remove", "feature");
}

/// The path travels as data: one ending in a space is still the one removed.
#[cfg(not(windows))]
#[gpui::test]
fn force_removal_keeps_a_path_that_ends_in_whitespace(cx: &mut gpui::TestAppContext) {
    force_removal_after_submodule_refusal(cx, "worktree-force-remove-space", "feature ");
}

#[gpui::test]
fn cancelled_force_removal_removes_nothing_and_asks_again(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) =
        open_store_view(cx, "worktree-force-remove-cancel");
    repo.block_worktree_removal(gitcomet_core::error::WorktreeRemovalBlocker::Changes);
    let linked = linked_worktree(&repo, &workdir, "feature");
    let removal = format!("remove:{}", linked.display());

    request_removal(&view, cx, repo_id, &linked, true);
    settle(&view, cx, &store, &repo, &removal, 1);
    let first = force_removal_offer(&view, cx).expect("the refusal offers to force the removal");
    click_force_removal(cx, "cancel", first.generation);
    super::branch::wait_until("the dismissal", || {
        store.snapshot().force_remove_worktree_prompts.is_empty()
    });
    settle(&view, cx, &store, &repo, &removal, 1);
    assert_eq!(force_removal_offer(&view, cx), None);

    request_removal(&view, cx, repo_id, &linked, false);
    settle(&view, cx, &store, &repo, &removal, 2);
    let second = force_removal_offer(&view, cx).expect("a second refusal asks again");
    assert_eq!(second.path, linked);
    assert_ne!(first.generation, second.generation);
    assert_eq!(first.delete_branch.as_deref(), Some("feat/x"));
    assert_eq!(second.delete_branch, None);
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.handle_prompt_toast_action(
                crate::view::toast_host::PromptToastAction::ForceRemoveWorktree(first),
                cx,
            );
        });
    });
    store.barrier_for_test().recv().unwrap();
    assert_eq!(
        store.snapshot().force_remove_worktree_prompts,
        [second],
        "the old answer cannot remove the worktree and its branch"
    );
    assert!(
        !repo
            .actions()
            .iter()
            .any(|done| done.starts_with("force-remove:")),
        "cancelling forces nothing"
    );
}

#[gpui::test]
fn removal_keeps_the_branch_unless_asked(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) = open_store_view(cx, "worktree-remove-keep");
    let linked = linked_worktree(&repo, &workdir, "feature");

    request_removal(&view, cx, repo_id, &linked, false);
    settle(
        &view,
        cx,
        &store,
        &repo,
        &format!("remove:{}", linked.display()),
        1,
    );

    assert!(
        !repo
            .actions()
            .iter()
            .any(|done| done.starts_with("delete-branch:")),
        "the branch survives a plain remove"
    );
}

#[gpui::test]
fn removal_deletes_the_ticked_branch_once_the_worktree_is_gone(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) = open_store_view(cx, "worktree-remove-branch");
    let linked = linked_worktree(&repo, &workdir, "feature");

    request_removal(&view, cx, repo_id, &linked, true);
    settle(
        &view,
        cx,
        &store,
        &repo,
        &format!("remove:{}", linked.display()),
        1,
    );
    super::branch::wait_until("the ticked branch to be deleted", || {
        repo.actions()
            .iter()
            .any(|done| done == "delete-branch:feat/x")
    });
}

#[gpui::test]
fn removal_checkbox_resets_when_the_dialog_reopens(cx: &mut gpui::TestAppContext) {
    let (view, cx, store, repo, repo_id, workdir) = open_store_view(cx, "worktree-remove-reset");
    let linked = linked_worktree(&repo, &workdir, "feature");
    open_popover(
        &view,
        cx,
        PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::RemoveConfirm {
                path: linked.clone(),
                branch: Some("feat/x".to_string()),
            },
        ),
    );
    click(cx, "worktree_remove_delete_branch");
    click(cx, "worktree_remove_cancel");

    request_removal(&view, cx, repo_id, &linked, false);
    settle(
        &view,
        cx,
        &store,
        &repo,
        &format!("remove:{}", linked.display()),
        1,
    );

    assert!(
        !repo
            .actions()
            .iter()
            .any(|done| done.starts_with("delete-branch:")),
        "a tick from an earlier dialog must not carry over"
    );
}

/// A refusal can land while another tab is active. Its toast shows there
/// too, naming the repository it is about.
#[gpui::test]
fn force_removal_toast_shows_over_another_repository_tab(cx: &mut gpui::TestAppContext) {
    let (origin, other) = (RepoId(1), RepoId(2));
    let (view, cx) = open_view(cx, repo_with_feature_worktree(origin), origin);
    let prompt = gitcomet_state::model::ForceRemoveWorktreePrompt {
        blocker: gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
        ..force_removal_prompt(1, origin, FEATURE)
    };
    let state_with_active = |active: RepoId| {
        Arc::new(gitcomet_state::model::AppState {
            repos: vec![
                repo_with_feature_worktree(origin),
                opening_repo_state(other, Path::new("/tmp/ws/other")),
            ],
            active_repo: Some(active),
            force_remove_worktree_prompts: vec![prompt.clone()],
            ..gitcomet_state::model::AppState::test_default()
        })
    };

    for active in [other, origin] {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(this, state_with_active(active), cx)
            });
        });
        redraw(cx);
        assert_eq!(popover_kind(&view, cx), None, "the offer opens no dialog");
        let toasts = force_removal_toasts(&view, cx);
        let [toast] = toasts.as_slice() else {
            panic!("one toast while {active:?} is active: {toasts:?}");
        };
        assert_eq!(toast.prompt, prompt);
        assert!(
            toast
                .lead()
                .starts_with("Git did not remove this worktree of main: "),
            "{}",
            toast.lead()
        );
        assert_eq!(toast.shown_path(), FEATURE);
        force_removal_bounds(cx, "toast", 1);
    }
}

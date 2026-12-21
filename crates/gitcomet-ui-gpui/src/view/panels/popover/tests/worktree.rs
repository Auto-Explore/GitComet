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
        PopoverKind::ForceRemoveWorktreeConfirm(gitcomet_state::model::ForceRemoveWorktreePrompt {
            generation: 1,
            repo_id,
            path: PathBuf::from(FEATURE),
            delete_branch: Some("feat/x".to_string()),
            blocker: gitcomet_core::error::WorktreeRemovalBlocker::Changes,
        }),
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

#[gpui::test]
fn force_removal_dialog_wraps_its_explanation_at_the_dialog_width(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_view(cx, repo_with_feature_worktree(repo_id), repo_id);
    open_popover(
        &view,
        cx,
        PopoverKind::ForceRemoveWorktreeConfirm(gitcomet_state::model::ForceRemoveWorktreePrompt {
            generation: 1,
            repo_id,
            path: PathBuf::from(FEATURE),
            delete_branch: Some("feat/x".to_string()),
            blocker: gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
        }),
    );

    let cancel = cx
        .debug_bounds("force_remove_worktree_cancel")
        .expect("cancel is drawn");
    let go = cx
        .debug_bounds("force_remove_worktree_go")
        .expect("Delete anyway is drawn");
    let width = cx.update(|_window, app| {
        DIALOG_460_WIDTH.preferred_px(crate::ui_scale::UiScale::from_percent(
            crate::ui_scale::current(app).percent,
        ))
    });
    assert!(
        go.right() - cancel.left() <= width,
        "the buttons stay within the dialog's {width:?}: {cancel:?} {go:?}"
    );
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

fn force_prompt_path(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
) -> Option<PathBuf> {
    match popover_kind(view, cx) {
        Some(PopoverKind::ForceRemoveWorktreeConfirm(prompt)) => Some(prompt.path),
        _ => None,
    }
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

    assert_eq!(
        force_prompt_path(&view, cx),
        Some(linked.clone()),
        "the refusal asks to force-remove the worktree the user chose"
    );
    assert_eq!(
        error_toast_count(&view, cx),
        0,
        "the prompt replaces the error"
    );

    click(cx, "force_remove_worktree_go");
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

    request_removal(&view, cx, repo_id, &linked, false);
    settle(&view, cx, &store, &repo, &removal, 1);
    click(cx, "force_remove_worktree_cancel");
    assert_eq!(popover_kind(&view, cx), None);

    request_removal(&view, cx, repo_id, &linked, false);
    settle(&view, cx, &store, &repo, &removal, 2);
    assert_eq!(
        force_prompt_path(&view, cx),
        Some(linked.clone()),
        "a second refusal asks again"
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

/// A refusal can land while another tab is active; the dialog then waits for
/// its repository instead of being dropped.
#[gpui::test]
fn force_removal_prompt_waits_for_its_repository_tab(cx: &mut gpui::TestAppContext) {
    let (origin, other) = (RepoId(1), RepoId(2));
    let (view, cx) = open_view(cx, repo_with_feature_worktree(origin), origin);
    let prompt = gitcomet_state::model::ForceRemoveWorktreePrompt {
        generation: 1,
        repo_id: origin,
        path: PathBuf::from(FEATURE),
        delete_branch: None,
        blocker: gitcomet_core::error::WorktreeRemovalBlocker::Submodules,
    };
    let state_with_active = |active: RepoId| {
        Arc::new(gitcomet_state::model::AppState {
            repos: vec![
                repo_with_feature_worktree(origin),
                opening_repo_state(other, Path::new("/tmp/ws/other")),
            ],
            active_repo: Some(active),
            force_remove_worktree_prompt: Some(prompt.clone()),
            ..gitcomet_state::model::AppState::test_default()
        })
    };

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with_active(other), cx)
        });
    });
    redraw(cx);
    assert_eq!(popover_kind(&view, cx), None, "not over another repository");

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, state_with_active(origin), cx)
        });
    });
    redraw(cx);
    assert_eq!(
        popover_kind(&view, cx),
        Some(PopoverKind::ForceRemoveWorktreeConfirm(prompt))
    );
}

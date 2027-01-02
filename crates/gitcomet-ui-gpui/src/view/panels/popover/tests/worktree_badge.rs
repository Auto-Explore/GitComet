use super::super::picker_nav::PickerNavRows;
use super::super::worktree_badge_picker::{self, WorktreeBadgeRow};
use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{
    Branch, CommitId, Remote, RemoteBranch, Upstream, UpstreamDivergence, Worktree,
};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use std::path::PathBuf;

fn worktree(path: &str, branch: Option<&str>, head: Option<&str>) -> Worktree {
    Worktree {
        bare: false,
        path: PathBuf::from(path),
        head: head.map(|h| CommitId(std::sync::Arc::from(h))),
        branch: branch.map(str::to_string),
        detached: branch.is_none(),
        last_activity: None,
        missing: false,
    }
}

/// A repo at `/tmp/ws/main` whose worktree list also contains two siblings.
fn repo_with_worktrees(repo_id: RepoId) -> RepoState {
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/ws/main"));
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree(
            "/tmp/ws/main",
            Some("main"),
            Some("399f41d0000000000000000000000000000000aa"),
        ),
        worktree(
            "/tmp/ws/feature",
            Some("feat/badges"),
            Some("a12bc3d0000000000000000000000000000000bb"),
        ),
        worktree(
            "/tmp/ws/detached",
            None,
            Some("cc9911220000000000000000000000000000cc11"),
        ),
    ]));
    repo
}

#[gpui::test]
fn worktree_folder_location_is_cached_until_menu_reopens(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("checkout");
    std::fs::create_dir(&path).unwrap();
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);
    let host = cx.update(|_window, app| view.read(app).popover_host.clone());
    let kind = PopoverKind::worktree(
        repo_id,
        WorktreePopoverKind::Menu {
            path: path.clone(),
            branch: None,
        },
    );
    let open = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            host.update(app, |host, cx| {
                host.open_popover_at(
                    kind.clone(),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
    };
    let disabled = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            host.update(app, |host, cx| {
                host.context_menu_model(&kind, cx)
                    .unwrap()
                    .items
                    .iter()
                    .find_map(|item| match item {
                        ContextMenuItem::Entry {
                            action,
                            disabled_reason,
                            ..
                        } if matches!(
                            action.as_ref(),
                            ContextMenuAction::OpenRepositoryLocation { .. }
                        ) =>
                        {
                            Some(disabled_reason.is_some())
                        }
                        _ => None,
                    })
                    .unwrap()
            })
        })
    };
    open(cx);
    assert!(!disabled(cx));
    std::fs::remove_dir(&path).unwrap();
    for _ in 0..3 {
        redraw(cx);
        assert!(
            !disabled(cx),
            "repainting a menu must not check the filesystem again"
        );
    }
    open(cx);
    assert!(
        disabled(cx),
        "reopening must refresh the cached availability"
    );
}

/// Opens the workspace badge picker over a state containing `repo`.
fn open_worktree_badge_picker(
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

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::worktree(repo_id, WorktreePopoverKind::BadgePicker),
                    gpui::point(gpui::px(120.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    redraw(cx);

    (view, cx)
}

#[gpui::test]
fn stale_worktree_hides_branch_actions_until_the_next_successful_scan(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut repo = repo_with_worktrees(repo_id);
    let path = PathBuf::from("/tmp/ws/feature");
    repo.worktree_dirty = Loadable::Ready(Arc::new(vec![
        gitcomet_core::domain::WorktreeDirtySummary {
            path: path.clone(),
            modified: 1,
            ..Default::default()
        },
    ]));
    Arc::make_mut(&mut repo.worktree_status_unknown).insert(path.clone());
    let (view, cx) = open_worktree_badge_picker(cx, repo.clone(), repo_id);
    let kind = PopoverKind::worktree(
        repo_id,
        WorktreePopoverKind::Menu {
            path,
            branch: Some("feat/badges".to_owned()),
        },
    );
    let has_branch_menu = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.clone();
            host.update(app, |host, cx| {
                host.context_menu_model(&kind, cx)
                    .unwrap()
                    .entry_labels()
                    .contains(&"Local branch")
            })
        })
    };
    assert!(!has_branch_menu(cx));
    Arc::make_mut(&mut repo.worktree_status_unknown).clear();
    repo.worktree_dirty_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx)
        });
    });
    redraw(cx);
    assert!(has_branch_menu(cx));
}

#[gpui::test]
fn resolving_folder_availability_keeps_the_open_worktree_submenu_selected(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut repo = repo_with_worktrees(repo_id);
    let path = PathBuf::from("/tmp/ws/feature");
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feat/badges".to_owned(),
        target: repo.worktrees.ready().unwrap()[1].head.clone().unwrap(),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_worktree_badge_picker(cx, repo, repo_id);
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    cx.update(|_, app| {
        host.update(app, |host, cx| {
            picker_row_menu::open(
                host,
                picker_row_menu::PickerRowMenuTarget::Worktree {
                    repo_id,
                    row: WorktreeBadgeRow::Worktree(path.clone()),
                },
                2,
                point(px(120.), px(72.)),
                cx,
            );
            host.worktree_menu_location_task = None;
        });
    });
    redraw(cx);
    assert!(
        cx.debug_bounds("context_menu_entry_label_Compare")
            .is_none()
    );
    let branch = cx
        .debug_bounds("context_menu_entry_label_Local branch")
        .unwrap();
    cx.simulate_click(branch.center(), gpui::Modifiers::default());
    redraw(cx);
    let compare = cx.debug_bounds("context_menu_entry_label_Compare").unwrap();
    cx.simulate_click(compare.center(), gpui::Modifiers::default());
    redraw(cx);
    assert!(cx.debug_bounds("context_submenu_2").is_some());
    cx.update(|_, app| {
        host.update(app, |host, cx| {
            host.worktree_menu_location = Some((path, Some(true)));
            cx.notify();
        });
    });
    redraw(cx);
    cx.simulate_keystrokes("left enter");
    redraw(cx);
    assert!(
        cx.debug_bounds("context_menu_compare_with_working_tree")
            .is_some()
    );
    cx.simulate_keystrokes("left left enter");
    redraw(cx);
    assert!(cx.debug_bounds("context_menu_rename_branch").is_some());
    assert!(cx.debug_bounds("context_submenu_2").is_none());
}

#[gpui::test]
fn worktree_picker_closes_branch_actions_on_checkout_change_and_reopens_on_the_live_branch(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let repo = repo_with_worktrees(repo_id);
    let (view, cx) = open_worktree_badge_picker(cx, repo.clone(), repo_id);
    let path = PathBuf::from("/tmp/ws/feature");
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    let open_branch = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            host.update(app, |host, cx| {
                picker_row_menu::open(
                    host,
                    picker_row_menu::PickerRowMenuTarget::Worktree {
                        repo_id,
                        row: WorktreeBadgeRow::Worktree(path.clone()),
                    },
                    2,
                    point(px(120.), px(72.)),
                    cx,
                );
            });
        });
        redraw(cx);
        let row = cx
            .debug_bounds("context_menu_entry_label_Local branch")
            .unwrap();
        cx.simulate_click(row.center(), gpui::Modifiers::default());
        redraw(cx);
        cx.debug_bounds("context_menu_rename_branch")
            .unwrap()
            .center()
    };
    open_branch(cx);
    let mut tab = opening_repo_state(RepoId(2), &path);
    tab.head_branch = Loadable::Ready("feat/new".to_owned());
    let mut state = app_state_with_repo(repo, repo_id);
    Arc::make_mut(&mut state).repos.push(tab);
    cx.update(|_, app| {
        view.update(app, |view, cx| push_test_state(view, state, cx));
    });
    redraw(cx);
    assert!(cx.debug_bounds("picker_row_menu").is_none());
    assert!(cx.debug_bounds("context_menu_rename_branch").is_none());
    assert_eq!(
        cx.update(|_, app| host.read(app).popover_kind_for_tests()),
        Some(PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::BadgePicker
        ))
    );
    let rename = open_branch(cx);
    cx.simulate_click(rename, gpui::Modifiers::default());
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| host.read(app).popover_kind_for_tests()),
        Some(PopoverKind::RenameBranchPrompt {
            repo_id,
            name: "feat/new".to_owned(),
            is_current_branch: false,
        })
    );
}

#[gpui::test]
fn worktree_badge_picker_lists_every_worktree_and_marks_the_current_one(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    let built = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = worktree_badge_picker::cached(host, repo_id, "");
        (built.payloads.to_vec(), built.marked_index)
    });
    let (rows, marked_index) = built;

    // Create row, then all three worktrees — including the current one, which
    // the Open picker deliberately hides.
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0], WorktreeBadgeRow::CreateNew);
    assert_eq!(
        rows[1],
        WorktreeBadgeRow::Worktree(PathBuf::from("/tmp/ws/main"))
    );
    assert_eq!(
        marked_index,
        Some(1),
        "the check must sit on the active worktree, indexed before filtering"
    );

    redraw(cx);
    for selector in [
        "picker_prompt_item_0",
        "picker_prompt_item_1",
        "picker_prompt_item_2",
        "picker_prompt_item_3",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "expected {selector} to render"
        );
    }
}

#[gpui::test]
fn worktree_badge_picker_create_row_survives_a_query_matching_no_worktree(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    let targets = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        worktree_badge_picker::cached(host, repo_id, "totally-new-thing").to_vec()
    });

    // `match_items` drops rows whose match text lacks the query, so the create
    // row has to carry the query itself.
    assert_eq!(
        targets,
        vec![WorktreeBadgeRow::CreateNew],
        "create row must stay reachable for a name that does not exist yet"
    );
}

#[gpui::test]
fn worktree_badge_picker_nav_targets_follow_the_rendered_row_order(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    let (targets, rendered) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let query = "feat";
        let targets = worktree_badge_picker::cached(host, repo_id, query).to_vec();
        // What the panel renders, resolved exactly the way PickerPrompt does.
        let built = worktree_badge_picker::cached(host, repo_id, query);
        let layout = crate::view::components::picker_prompt_layout(&built.items, query);
        let rendered: Vec<_> = layout
            .item_indices
            .iter()
            .map(|ix| built.payloads[*ix].clone())
            .collect();
        (targets, rendered)
    });

    assert_eq!(
        targets, rendered,
        "keyboard order must match render order or Enter opens the wrong worktree"
    );
    assert!(targets.contains(&WorktreeBadgeRow::Worktree(PathBuf::from(
        "/tmp/ws/feature"
    ))));
}

#[gpui::test]
fn worktree_badge_picker_filters_worktrees_by_name_branch_and_path(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    let by_branch = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        worktree_badge_picker::cached(host, repo_id, "badges").to_vec()
    });

    assert_eq!(
        by_branch,
        vec![
            WorktreeBadgeRow::CreateNew,
            WorktreeBadgeRow::Worktree(PathBuf::from("/tmp/ws/feature")),
        ],
        "a branch-name query should find its worktree"
    );

    // The path sits on the row's secondary line; it must still filter from there.
    let by_path = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        worktree_badge_picker::cached(host, repo_id, "ws/detached").to_vec()
    });

    assert_eq!(
        by_path,
        vec![
            WorktreeBadgeRow::CreateNew,
            WorktreeBadgeRow::Worktree(PathBuf::from("/tmp/ws/detached")),
        ],
        "a path query should find its worktree from the detail line"
    );
}

#[gpui::test]
fn a_filtered_worktree_row_menu_keeps_enter_and_fits_a_zoomed_window(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);
    cx.simulate_input("badges");
    redraw(cx);
    let host = cx.update(|_, app| view.read(app).popover_host.clone());
    cx.update(|_, app| {
        host.update(app, |host, cx| {
            picker_row_menu::open(
                host,
                picker_row_menu::PickerRowMenuTarget::Worktree {
                    repo_id,
                    row: WorktreeBadgeRow::Worktree("/tmp/ws/feature".into()),
                },
                1,
                point(px(120.), px(72.)),
                cx,
            );
        });
    });
    redraw(cx);
    assert!(cx.debug_bounds("picker_row_menu").is_some());
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert!(cx.debug_bounds("picker_row_menu").is_some());

    crate::view::panels::tests::set_ui_scale_percent_for_test(cx, &view, 200);
    cx.simulate_resize(size(px(600.), px(800.)));
    redraw(cx);
    let menu = cx.debug_bounds("picker_row_menu").unwrap();
    assert!(
        menu.left() >= px(32.) && menu.right() <= px(568.),
        "{menu:?}"
    );
}

#[gpui::test]
fn worktree_badge_picker_enter_reaches_the_create_row_without_arrowing(
    cx: &mut gpui::TestAppContext,
) {
    // "Select or type to create a worktree": typing then Enter must act, even
    // though nothing was arrowed to (selection starts as None).
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    cx.simulate_input("shiny");
    simulate_key_press(cx, "enter");
    redraw(cx);

    let kind = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        matches!(
            kind,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                ..
            })
        ),
        "Enter after typing should reach the create row, got {kind:?}"
    );
}

#[gpui::test]
fn worktree_badge_picker_enter_on_empty_query_stays_inert(cx: &mut gpui::TestAppContext) {
    // A stray Enter on the freshly opened picker must not create anything.
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    simulate_key_press(cx, "enter");
    redraw(cx);

    let kind = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        matches!(
            kind,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                ..
            })
        ),
        "picker should still be open and unchanged, got {kind:?}"
    );
}

#[gpui::test]
fn worktree_badge_picker_escape_closes(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(is_open, "expected the workspace picker to open");

    simulate_key_press(cx, "escape");
    redraw(cx);

    let is_open = cx.update(|_window, app| view.read(app).popover_host.read(app).is_open());
    assert!(!is_open, "expected Escape to close the workspace picker");
}

#[gpui::test]
fn worktree_badge_picker_create_row_opens_the_add_dialog_prefilled(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                worktree_badge_picker::activate(
                    host,
                    repo_id,
                    WorktreeBadgeRow::CreateNew,
                    "shiny",
                    window,
                    cx,
                );
            });
        });
    });
    redraw(cx);

    let kind = cx.update(|_window, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert!(
        matches!(
            kind,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                ..
            })
        ),
        "create row should hand off to the Add-worktree dialog, got {kind:?}"
    );

    let (path, reference, create_branch, new_branch) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        (
            host.worktree_path_input_text_for_tests(app),
            host.worktree_ref_source_target.label(),
            host.worktree_add_create_branch,
            host.worktree_new_branch_input.read(app).text().to_string(),
        )
    });
    assert_eq!(
        PathBuf::from(path),
        PathBuf::from("/tmp/ws/main-shiny"),
        "a prefilled branch determines the folder"
    );
    // A new branch off the head the row's "based on <head>" label names; git
    // would refuse to check `main` itself out a second time.
    assert_eq!(reference, "main");
    assert!(create_branch);
    assert_eq!(new_branch, "shiny");
}

/// The action-bar badges themselves: rendering, labels, and the popovers they open.
mod badges {
    use super::*;

    fn repo_with_upstream(repo_id: RepoId) -> RepoState {
        let mut repo = repo_with_worktrees(repo_id);
        let target = CommitId(Arc::from("1111111111111111111111111111111111111111"));
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: "main".to_string(),
            target: target.clone(),
            upstream: Some(Upstream {
                remote: "origin".to_string(),
                branch: "main".to_string(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
            remote: "origin".to_string(),
            name: "main".to_string(),
            target,
        }]));
        repo
    }

    fn repo_without_upstream(repo_id: RepoId) -> RepoState {
        let mut repo = repo_with_worktrees(repo_id);
        let target = CommitId(Arc::from("1111111111111111111111111111111111111111"));
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: "main".to_string(),
            target: target.clone(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
            name: "origin".to_string(),
            url: None,
            default_branch: None,
        }]));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
            remote: "origin".to_string(),
            name: "main".to_string(),
            target,
        }]));
        repo
    }

    fn draw_with_repo(
        cx: &mut gpui::TestAppContext,
        repo: RepoState,
        repo_id: RepoId,
    ) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = GitCometView::open_test_window(cx, store, events);

        cx.update(|window, app| {
            crate::app::bind_text_input_keys_for_test(app);
            view.update(app, |this, cx| {
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
            let _ = window.draw(app);
        });
        redraw(cx);

        (view, cx)
    }

    #[gpui::test]
    fn both_badges_render_when_a_repo_is_open(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = draw_with_repo(cx, repo_with_worktrees(repo_id), repo_id);

        assert!(
            cx.debug_bounds("worktree_badge").is_some(),
            "expected the workspace badge on the action bar"
        );
        assert!(
            cx.debug_bounds("branch_badge").is_some(),
            "expected the branch badge on the action bar"
        );
    }

    #[gpui::test]
    fn push_warning_tracks_branch_default_and_shared_preference(cx: &mut gpui::TestAppContext) {
        use gitcomet_state::model::{RepositoryPreferencesSnapshot, SharedRepositoryPreferences};
        let repo_id = RepoId(1);
        let mut repo = repo_with_upstream(repo_id);
        let remote = |name: &str| {
            Loadable::Ready(Arc::new(vec![Remote {
                name: "origin".into(),
                url: None,
                default_branch: Some(name.into()),
            }]))
        };
        repo.remotes = remote("main");
        repo.upstream_divergence = Loadable::Ready(Some(UpstreamDivergence {
            ahead: 2,
            behind: 0,
        }));
        let (view, cx) = draw_with_repo(cx, repo.clone(), repo_id);
        let id = "default_branch_push_warning";
        assert!(cx.debug_bounds(id).is_none());
        let arrow = cx.debug_bounds("push_arrow").unwrap();
        let normal = cx.debug_bounds("push_main").unwrap();
        let update = |cx: &mut gpui::VisualTestContext, repo: &RepoState| {
            cx.update(|_, app| {
                view.update(app, |this, cx| {
                    push_test_state(this, app_state_with_repo(repo.clone(), repo_id), cx);
                });
            });
            redraw(cx);
        };
        repo.head_branch = Loadable::Ready("feat/login".into());
        repo.head_branch_rev += 1;
        if let Loadable::Ready(branches) = &mut repo.branches {
            Arc::make_mut(branches)[0].name = "feat/login".into();
        }
        repo.branches_rev += 1;
        update(cx, &repo);
        let button = cx.debug_bounds("push_main").unwrap();
        let warning = cx.debug_bounds(id).unwrap();
        assert!(cx.debug_bounds("push_arrow").is_none());
        assert_eq!(button.size, normal.size);
        assert_eq!(warning.size, arrow.size);
        assert_eq!(warning.origin - button.origin, arrow.origin - normal.origin);
        let tooltip = crate::kit::test_support::hover_tooltip(cx, "push_main").unwrap();
        assert!(tooltip.starts_with("Push 2 ahead\norigin/main\n"));
        assert!(tooltip.contains("feat/login tracks origin/main"));
        assert!(tooltip.contains("default branch"));
        assert!(tooltip.contains("disable this warning in Repository Settings"));
        repo.push_in_flight = 1;
        repo.ops_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_none());
        assert!(cx.debug_bounds("push_arrow").is_none());
        repo.push_in_flight = 0;
        repo.ops_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_some());
        let tracked = repo.branches.clone();
        if let Loadable::Ready(branches) = &mut repo.branches {
            let branch = &mut Arc::make_mut(branches)[0];
            branch.publication = gitcomet_core::domain::BranchPublication::UpstreamGone(Arc::new(
                branch.upstream.take().unwrap(),
            ));
        }
        repo.branches_rev += 1;
        update(cx, &repo);
        let badge = crate::kit::test_support::hover_tooltip(cx, "upstream_badge").unwrap();
        assert!(badge.contains("tracking ref for origin/main is missing"));
        let warning = crate::kit::test_support::hover_tooltip(cx, id).unwrap();
        assert!(warning.contains("upstream for feat/login is origin/main"));
        assert!(warning.contains("local tracking ref is missing"));
        if let Loadable::Ready(branches) = &mut repo.branches {
            Arc::make_mut(branches)[0].publication = Default::default();
        }
        repo.branches_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_none());
        repo.branches = tracked;
        repo.branches_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_some());
        repo.remotes = remote("other");
        repo.remotes_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_none());
        repo.remotes = remote("main");
        repo.remotes_rev += 1;
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_some());
        repo.shared_preferences = Some(RepositoryPreferencesSnapshot {
            key: repo.repository_key(),
            revision: 1,
            preferences: Arc::new(SharedRepositoryPreferences {
                warn_on_default_branch_push: false,
                ..Default::default()
            }),
        });
        update(cx, &repo);
        assert!(cx.debug_bounds(id).is_none());
        assert!(cx.debug_bounds("push_arrow").is_some());
        assert_eq!(
            crate::kit::test_support::hover_tooltip(cx, "push_main").as_deref(),
            Some("Push 2 ahead\norigin/main")
        );
    }

    #[gpui::test]
    fn upstream_badge_arrow_pull_and_push_follow_the_local_branch(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = draw_with_repo(cx, repo_with_upstream(repo_id), repo_id);

        let branch = cx.debug_bounds("branch_badge").expect("branch badge");
        let arrow = cx.debug_bounds("upstream_arrow").expect("upstream arrow");
        let upstream = cx.debug_bounds("upstream_badge").expect("upstream badge");
        let pull = cx.debug_bounds("pull").expect("pull button");
        let push = cx.debug_bounds("push").expect("push button");

        assert!(arrow.origin.x >= branch.origin.x + branch.size.width);
        assert!(upstream.origin.x >= arrow.origin.x + arrow.size.width);
        assert!(pull.origin.x >= upstream.origin.x + upstream.size.width);
        assert!(push.origin.x >= pull.origin.x + pull.size.width);
    }

    #[gpui::test]
    fn empty_upstream_badge_stays_between_the_branch_and_pull_push(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = draw_with_repo(cx, repo_without_upstream(repo_id), repo_id);

        let branch = cx.debug_bounds("branch_badge").expect("branch badge");
        let arrow = cx.debug_bounds("upstream_arrow").expect("upstream arrow");
        let upstream = cx
            .debug_bounds("upstream_badge")
            .expect("empty upstream badge");
        let pull = cx.debug_bounds("pull").expect("pull button");
        let push = cx.debug_bounds("push").expect("push button");

        assert!(arrow.origin.x >= branch.origin.x + branch.size.width);
        assert!(upstream.origin.x >= arrow.origin.x + arrow.size.width);
        assert!(pull.origin.x >= upstream.origin.x + upstream.size.width);
        assert!(push.origin.x >= pull.origin.x + pull.size.width);
    }

    #[gpui::test]
    fn empty_upstream_badge_still_opens_its_picker(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = draw_with_repo(cx, repo_without_upstream(repo_id), repo_id);

        let center = cx.debug_bounds("upstream_badge").expect("badge").center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        redraw(cx);

        let kind = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        });
        assert_eq!(
            kind,
            Some(PopoverKind::upstream_picker(repo_id, "main".to_string()))
        );
    }

    /// Every density must fit: Comfortable and Spacious widen every control.
    const ALL_DENSITIES: [crate::appearance::UiDensity; 3] = crate::appearance::UiDensity::ALL;

    #[gpui::test]
    fn tracked_branch_actions_stay_reachable_at_supported_narrow_widths_compact(
        cx: &mut gpui::TestAppContext,
    ) {
        assert_tracked_branch_actions_reachable(cx, ALL_DENSITIES[0]);
    }

    #[gpui::test]
    fn tracked_branch_actions_stay_reachable_at_supported_narrow_widths_comfortable(
        cx: &mut gpui::TestAppContext,
    ) {
        assert_tracked_branch_actions_reachable(cx, ALL_DENSITIES[1]);
    }

    #[gpui::test]
    fn tracked_branch_actions_stay_reachable_at_supported_narrow_widths_spacious(
        cx: &mut gpui::TestAppContext,
    ) {
        assert_tracked_branch_actions_reachable(cx, ALL_DENSITIES[2]);
    }

    fn assert_tracked_branch_actions_reachable(
        cx: &mut gpui::TestAppContext,
        density: crate::appearance::UiDensity,
    ) {
        cx.update(|app| crate::appearance::pin_density_for_test(app, density));
        let repo_id = RepoId(1);
        let mut repo = repo_with_upstream(repo_id);
        let branch = "feature/current-with-a-representative-name".to_string();
        let default = "release/default-with-a-representative-name";
        repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
            name: "origin".into(),
            url: None,
            default_branch: Some(default.into()),
        }]));
        repo.head_branch = Loadable::Ready(branch.clone());
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: branch,
            target: CommitId(Arc::from("1111111111111111111111111111111111111111")),
            upstream: Some(Upstream {
                remote: "origin".to_string(),
                branch: default.into(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.upstream_divergence = Loadable::Ready(Some(UpstreamDivergence {
            ahead: 999,
            behind: 999,
        }));
        let (_view, cx) = draw_with_repo(cx, repo, repo_id);

        // Exercise compact mode and one pixel beyond each responsive
        // breakpoint (they move out at roomier densities), where a label
        // expansion is most likely to overflow.
        let [compact_max, condensed_max] =
            crate::view::panels::action_bar_breakpoints(crate::appearance::Appearance {
                density,
                ..crate::appearance::Appearance::default()
            });
        for width in [
            820.0,
            961.0,
            compact_max.floor() + 1.0,
            condensed_max.floor() + 1.0,
        ] {
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(560.0)));
            redraw(cx);
            let viewport = cx.update(|window, _app| window.viewport_size());
            let left_group = cx.debug_bounds("left_action_group").expect("left group");
            let right_group = cx.debug_bounds("right_action_group").expect("right group");
            assert!(
                left_group.right() <= right_group.left(),
                "action groups must not overlap at {width}px {density:?}: {left_group:?}, {right_group:?}"
            );
            for selector in [
                "global_nav",
                "worktree_badge",
                "branch_badge",
                "upstream_badge",
                "pull",
                "push",
                "default_branch_push_warning",
                "create_branch",
                "stash",
            ] {
                let bounds = cx
                    .debug_bounds(selector)
                    .unwrap_or_else(|| panic!("missing {selector} at {width}px window width"));
                assert!(
                    bounds.left() >= gpui::px(0.0) && bounds.right() <= viewport.width,
                    "{selector} must remain inside the {viewport:?} viewport at {width}px, got {bounds:?}"
                );
                let containing_group = if matches!(
                    selector,
                    "global_nav"
                        | "worktree_badge"
                        | "branch_badge"
                        | "upstream_badge"
                        | "pull"
                        | "push"
                        | "default_branch_push_warning"
                ) {
                    left_group
                } else {
                    right_group
                };
                assert!(
                    bounds.left() >= containing_group.left()
                        && bounds.right() <= containing_group.right(),
                    "{selector} must not be clipped by its action group at {width}px {density:?}: {bounds:?} outside {containing_group:?}"
                );
            }
        }
    }

    #[gpui::test]
    fn merge_controls_stay_reachable_at_the_minimum_window_width(cx: &mut gpui::TestAppContext) {
        for density in ALL_DENSITIES {
            assert_merge_controls_reachable(cx, density);
        }
    }

    fn assert_merge_controls_reachable(
        cx: &mut gpui::TestAppContext,
        density: crate::appearance::UiDensity,
    ) {
        cx.update(|app| crate::appearance::pin_density_for_test(app, density));
        let repo_id = RepoId(1);
        let mut repo = repo_with_upstream(repo_id);
        repo.merge_commit_message = Loadable::Ready(Some("Merge topic".to_string()));
        let (_view, cx) = draw_with_repo(cx, repo, repo_id);

        cx.simulate_resize(gpui::size(gpui::px(820.0), gpui::px(560.0)));
        redraw(cx);
        let left_group = cx.debug_bounds("left_action_group").expect("left group");
        let controls = cx.debug_bounds("merge_controls").expect("merge controls");
        assert!(
            controls.left() >= left_group.left() && controls.right() <= left_group.right(),
            "merge controls must not be clipped at minimum width ({density:?}): {controls:?} outside {left_group:?}"
        );
    }

    #[gpui::test]
    fn badges_sit_after_the_global_nav_arrows(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (_view, cx) = draw_with_repo(cx, repo_with_worktrees(repo_id), repo_id);

        let forward = cx
            .debug_bounds("global_nav_forward")
            .or_else(|| cx.debug_bounds("global_nav"))
            .map(|b| b.origin.x);
        let workspace = cx
            .debug_bounds("worktree_badge")
            .expect("workspace badge")
            .origin
            .x;
        let branch = cx
            .debug_bounds("branch_badge")
            .expect("branch badge")
            .origin
            .x;

        if let Some(forward) = forward {
            assert!(
                workspace > forward,
                "workspace badge should follow the nav arrows"
            );
        }
        assert!(
            branch > workspace,
            "branch badge should follow the workspace badge"
        );
    }

    #[gpui::test]
    fn clicking_the_worktree_badge_opens_the_worktree_picker(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = draw_with_repo(cx, repo_with_worktrees(repo_id), repo_id);

        let center = cx.debug_bounds("worktree_badge").expect("badge").center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        redraw(cx);

        let kind = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        });
        assert!(
            matches!(
                kind,
                Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                    ..
                })
            ),
            "expected the workspace picker, got {kind:?}"
        );
    }

    #[gpui::test]
    fn clicking_the_branch_badge_opens_the_checkout_picker(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = draw_with_repo(cx, repo_with_worktrees(repo_id), repo_id);

        let center = cx.debug_bounds("branch_badge").expect("badge").center();
        cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        redraw(cx);

        let kind = cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        });
        assert_eq!(
            kind,
            Some(PopoverKind::BranchPicker {
                purpose: BranchPickerPurpose::Checkout
            }),
            "expected the checkout picker"
        );
    }

    #[gpui::test]
    fn branch_badge_is_hidden_until_the_head_branch_loads(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_worktrees(repo_id);
        repo.head_branch = Loadable::Loading;
        let (_view, cx) = draw_with_repo(cx, repo, repo_id);

        assert!(
            cx.debug_bounds("branch_badge").is_none(),
            "no branch badge before HEAD is known"
        );
        assert!(
            cx.debug_bounds("worktree_badge").is_some(),
            "the workspace badge does not depend on HEAD"
        );
    }

    #[gpui::test]
    fn detached_head_still_renders_a_badge(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let mut repo = repo_with_worktrees(repo_id);
        // Detached HEAD surfaces as the literal string "HEAD".
        repo.head_branch = Loadable::Ready("HEAD".to_string());
        let (_view, cx) = draw_with_repo(cx, repo, repo_id);

        assert!(
            cx.debug_bounds("branch_badge").is_some(),
            "a detached HEAD should still offer the checkout picker"
        );
    }

    #[gpui::test]
    fn no_badges_without_an_active_repo(cx: &mut gpui::TestAppContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (_view, cx) = GitCometView::open_test_window(cx, store, events);
        redraw(cx);

        assert!(cx.debug_bounds("worktree_badge").is_none());
        assert!(cx.debug_bounds("branch_badge").is_none());
    }

    #[gpui::test]
    fn filtered_worktree_menu_enter_requires_a_highlighted_action(cx: &mut gpui::TestAppContext) {
        let repo_id = RepoId(1);
        let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);
        super::super::check_filtered_row_menu_enter("picker_prompt_item_2", &view, cx);
    }

    /// Right-clicking a worktree row floats the very menu that worktree's sidebar
    /// row opens — asserted against that model, so the two cannot drift apart.
    #[gpui::test]
    fn right_clicking_a_worktree_row_offers_the_sidebar_worktree_menu(
        cx: &mut gpui::TestAppContext,
    ) {
        let repo_id = RepoId(1);
        let (view, cx) = open_worktree_badge_picker(cx, repo_with_worktrees(repo_id), repo_id);

        // Row 0 is the create row, which has no menu; the worktrees follow it.
        let row = cx
            .debug_bounds("picker_prompt_item_1")
            .expect("expected a worktree row");
        let at = row.center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
        cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::default(),
            button: MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });

        assert!(
            cx.debug_bounds("picker_row_menu").is_some(),
            "right-clicking a worktree row should open its menu"
        );
        assert!(
            cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
            "the picker stays open underneath its row menu"
        );

        let host = cx.update(|_window, app| view.read(app).popover_host.clone());
        let (menu_labels, sidebar_labels, path) = cx.update(|_window, app| {
            host.update(app, |host, cx| {
                let entries = |model: ContextMenuModel| {
                    model
                        .entry_labels()
                        .into_iter()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                };
                let menu = host
                    .picker_row_menu
                    .as_ref()
                    .expect("a menu should be open")
                    .clone();
                let row = worktree_badge_picker::cached(host, repo_id, "")
                    .to_vec()
                    .into_iter()
                    .find_map(|row| match row {
                        worktree_badge_picker::WorktreeBadgeRow::Worktree(path) => Some(path),
                        _ => None,
                    })
                    .expect("a worktree row");
                let branch = match &host
                    .state
                    .repos
                    .iter()
                    .find(|repo| repo.id == repo_id)
                    .expect("the repo")
                    .worktrees
                {
                    Loadable::Ready(worktrees) => worktrees
                        .iter()
                        .find(|worktree| worktree.path == row)
                        .and_then(|worktree| worktree.branch.clone()),
                    _ => None,
                };
                (
                    entries(menu.model_for_test(host, cx)),
                    entries(
                        host.context_menu_model(
                            &PopoverKind::worktree(
                                repo_id,
                                WorktreePopoverKind::Menu {
                                    path: row.clone(),
                                    branch,
                                },
                            ),
                            cx,
                        )
                        .expect("the sidebar's worktree menu"),
                    ),
                    row,
                )
            })
        });
        assert!(
            !menu_labels.is_empty(),
            "the menu for {path:?} must have entries"
        );
        assert_eq!(
            menu_labels, sidebar_labels,
            "the row menu must offer exactly what the worktree's sidebar row offers"
        );

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        assert!(cx.debug_bounds("picker_row_menu").is_none());
        assert!(
            cx.update(|_window, app| view.read(app).popover_host.read(app).is_open()),
            "the first Escape closes the menu, not the picker"
        );
    }
}

/// Records every repository its store tries to open.
struct RecordingOpenBackend(std::sync::mpsc::Sender<PathBuf>);

impl GitBackend for RecordingOpenBackend {
    fn open(&self, workdir: &Path) -> Result<Arc<dyn GitRepository>> {
        let _ = self.0.send(workdir.to_path_buf());
        Err(Error::new(ErrorKind::Unsupported("recording backend")))
    }
}

/// Picking a worktree opens it in the invoking window even when another
/// workspace already contains it.
#[gpui::test]
fn picking_a_worktree_open_elsewhere_uses_the_invoking_window(cx: &mut gpui::TestAppContext) {
    cx.update(|app| crate::workspaces::initialize_for_test(app, Vec::new()));
    let feature = std::env::temp_dir().join("ws/feature");

    let (owner_store, owner_events) = AppStore::new_test(Arc::new(TestBackend));
    let owner =
        cx.add_window(|window, cx| GitCometView::new(owner_store, owner_events, None, window, cx));
    let owner_repo = RepoId(2);
    owner
        .update(cx, |view, _window, cx| {
            crate::view::test_support::apply_state_snapshot_for_test(
                view,
                app_state_with_repo(opening_repo_state(owner_repo, &feature), owner_repo),
                cx,
            );
        })
        .expect("install the owner's repository");

    let (opened_tx, opened_rx) = std::sync::mpsc::channel();
    let (store, events) = AppStore::new_test(Arc::new(RecordingOpenBackend(opened_tx)));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(1);
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                app_state_with_repo(repo_with_worktrees(repo_id), repo_id),
                cx,
            );
            this.popover_host.update(cx, |host, cx| {
                worktree_badge_picker::activate(
                    host,
                    repo_id,
                    WorktreeBadgeRow::Worktree(feature.clone()),
                    "",
                    window,
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();

    assert_eq!(
        opened_rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("open in the invoking window"),
        feature
    );
    let owners = cx.update(|_window, app| crate::app::windows_owning_repo_for_test(app, &feature));
    let invoking_window = cx.update(|window, _| window.window_handle().window_id());
    assert_eq!(owners.len(), 2);
    assert!(owners.contains(&owner.window_id()));
    assert!(owners.contains(&invoking_window));
}

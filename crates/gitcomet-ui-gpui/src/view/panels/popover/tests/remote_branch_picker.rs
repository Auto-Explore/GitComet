use super::super::host::upstream_prompt_submission;
use super::super::picker_nav::PickerNavRows as _;
use super::super::remote_branch_picker::{self, RemoteBranchNavTarget, RemoteBranchTarget};
use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{Branch, CommitId, Remote, RemoteBranch, Upstream};
use gitcomet_state::model::{Loadable, RepoId, RepoState};
use gitcomet_state::msg::BranchOp;

fn upstream_spec(repo_id: RepoId, branch: &str) -> RemoteBranchPickerSpec {
    RemoteBranchPickerSpec {
        repo_id,
        branch: branch.to_string(),
        purpose: RemoteBranchPurpose::SetUpstream,
    }
}

fn oid(value: &str) -> CommitId {
    CommitId(Arc::from(value))
}

fn tracked_repo(repo_id: RepoId) -> RepoState {
    let mut repo = opening_repo_state(repo_id, Path::new("/tmp/upstream-picker"));
    repo.head_branch = Loadable::Ready("feature/current".to_string());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature/current".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: Some(Upstream {
            remote: "mirror".to_string(),
            branch: "feature/current".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo.remotes = Loadable::Ready(Arc::new(vec![
        Remote {
            name: "origin".to_string(),
            url: None,
            default_branch: None,
        },
        Remote {
            name: "mirror".to_string(),
            url: None,
            default_branch: None,
        },
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        RemoteBranch {
            remote: "origin".to_string(),
            name: "main".to_string(),
            target: oid("2222222222222222222222222222222222222222"),
        },
        RemoteBranch {
            remote: "origin".to_string(),
            name: "HEAD".to_string(),
            target: oid("2222222222222222222222222222222222222222"),
        },
        RemoteBranch {
            remote: "mirror".to_string(),
            name: "feature/current".to_string(),
            target: oid("1111111111111111111111111111111111111111"),
        },
        RemoteBranch {
            remote: "removed".to_string(),
            name: "stale".to_string(),
            target: oid("3333333333333333333333333333333333333333"),
        },
    ]));
    repo
}

fn untracked_repo(repo_id: RepoId) -> RepoState {
    let mut repo = tracked_repo(repo_id);
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature/current".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    repo
}

fn open_popover(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
    kind: PopoverKind,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let repo_id = repo.id;
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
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
                    kind,
                    gpui::point(gpui::px(160.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        });
    });
    redraw(cx);
    (view, cx)
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.run_until_parked();
    redraw(cx);
}

#[gpui::test]
fn remote_branch_picker_lists_live_remote_branches_and_marks_current(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    let (targets, marked, first_section) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = remote_branch_picker::cached(host, &upstream_spec(repo_id, &branch), "");
        (
            built.payloads.to_vec(),
            built.marked_index,
            built.items[0].section_label().cloned(),
        )
    });
    assert_eq!(
        targets,
        vec![
            RemoteBranchTarget {
                remote: "mirror".to_string(),
                branch: "feature/current".to_string(),
            },
            RemoteBranchTarget {
                remote: "origin".to_string(),
                branch: "main".to_string(),
            },
        ],
        "the current upstream must lead the checkout-style rows; HEAD symrefs and removed remotes must not be offered"
    );
    assert_eq!(marked, Some(0));
    assert_eq!(first_section.as_deref(), Some("Remote Branches"));
    assert!(cx.debug_bounds("upstream_unlink").is_some());
    let unlink = cx.debug_bounds("upstream_unlink").expect("unlink row");
    let first_branch = cx
        .debug_bounds("picker_prompt_item_0")
        .expect("first remote branch row");
    assert!(
        unlink.bottom() < first_branch.top(),
        "the unlink section must precede the remote-branch list with a gap"
    );
}

#[gpui::test]
fn remote_branch_picker_filters_by_full_remote_branch_name(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    let targets = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        remote_branch_picker::nav_targets(host, &upstream_spec(repo_id, &branch), "mirror/feature")
            .to_vec()
    });
    assert_eq!(
        targets,
        vec![
            RemoteBranchNavTarget::Unlink,
            RemoteBranchNavTarget::Branch(RemoteBranchTarget {
                remote: "mirror".to_string(),
                branch: "feature/current".to_string(),
            }),
        ],
        "unlink stays keyboard-reachable even while branch rows are filtered"
    );
}

#[gpui::test]
fn a_pruned_upstream_can_still_be_unlinked(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current";
    let mut repo = untracked_repo(repo_id);
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches)[0].publication = gitcomet_core::domain::BranchPublication::UpstreamGone(
        Upstream {
            remote: "mirror".into(),
            branch: "pruned".into(),
        }
        .into(),
    );
    let (_view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::upstream_picker(repo_id, branch.into()),
    );
    assert!(cx.debug_bounds("upstream_unlink").is_some());
    assert!(cx.debug_bounds("upstream_create_new").is_none());
}

#[gpui::test]
fn untracked_remote_branch_picker_offers_create_new_instead_of_unlink(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    let targets = cx.update(|_window, app| {
        remote_branch_picker::nav_targets(
            view.read(app).popover_host.read(app),
            &upstream_spec(repo_id, &branch),
            "",
        )
    });
    assert_eq!(targets.get(0), Some(RemoteBranchNavTarget::CreateNew));
    assert!(cx.debug_bounds("upstream_create_new").is_some());
    assert!(cx.debug_bounds("upstream_unlink").is_none());
    let create = cx
        .debug_bounds("upstream_create_new")
        .expect("create-new row");
    let first_branch = cx
        .debug_bounds("picker_prompt_item_0")
        .expect("first remote branch row");
    assert!(
        create.bottom() < first_branch.top(),
        "the create-new section must precede the remote-branch list with a gap"
    );
}

#[gpui::test]
fn upstream_create_new_opens_the_set_only_prompt(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    click(cx, "upstream_create_new");

    let (kind, remote_branch) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        (
            host.popover_kind_for_tests(),
            host.push_upstream_branch_input.read(app).text().to_string(),
        )
    });
    assert_eq!(
        kind,
        Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: Some(crate::view::branch_ops::NamedUpstream::Configure(
                branch.clone()
            )),
        })
    );
    assert_eq!(remote_branch, branch);
    assert!(cx.debug_bounds("push_upstream_go").is_some());
}

#[test]
fn set_only_prompt_builds_a_config_action_without_a_push() {
    let kind = PopoverKind::PushSetUpstreamPrompt {
        repo_id: RepoId(1),
        remote: "origin".to_string(),
        target: Some(crate::view::branch_ops::NamedUpstream::Configure(
            "feature/current".to_string(),
        )),
    };

    let message = upstream_prompt_submission(
        &kind,
        &untracked_repo(RepoId(1)),
        "mirror".to_string(),
        "review/current".to_string(),
    )
    .expect("upstream prompt submission");
    assert!(matches!(
        message,
        Msg::BranchOp {
            repo_id: RepoId(1),
            op: BranchOp::SetUpstream {
                branch,
                upstream: Upstream { remote, branch: remote_branch },
            },
        } if branch == "feature/current"
            && remote == "mirror"
            && remote_branch == "review/current"
    ));
}

/// Open the picker for the untracked branch `topic` with `feature/current`
/// checked out. The store runs its commands on `tracking`.
fn open_picker_for_a_branch_not_checked_out(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    Arc<super::branch::TrackingRepo>,
) {
    let repo_id = RepoId(1);
    let mut repo = untracked_repo(repo_id);
    let tracking = Arc::new(super::branch::TrackingRepo::new(repo.spec.workdir.clone()));
    repo.branches = Loadable::Ready(Arc::new(
        ["feature/current", "topic"]
            .into_iter()
            .map(|name| Branch {
                name: name.to_string(),
                target: oid("1111111111111111111111111111111111111111"),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .collect(),
    ));
    let state = app_state_with_repo(repo.clone(), repo_id);
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::BranchMenu {
            repo_id,
            target: BranchMenuTarget::local("topic"),
        },
    );
    click(cx, "context_menu_update_or_push_topic");
    click(cx, "context_menu_set_upstream_branch");
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()),
        Some(PopoverKind::upstream_picker(repo_id, "topic".into()))
    );
    cx.update(|_window, app| {
        let store = &view.read(app).store;
        store.replace_snapshot_for_test(state);
        store.insert_repo_for_test(repo_id, tracking.clone());
    });
    (view, cx, tracking)
}

/// Picking a remote branch sets the upstream of the branch the picker
/// names, though another branch is checked out.
#[gpui::test]
fn remote_branch_picker_sets_the_upstream_of_a_branch_not_checked_out(
    cx: &mut gpui::TestAppContext,
) {
    let (_view, cx, tracking) = open_picker_for_a_branch_not_checked_out(cx);

    click(cx, "picker_prompt_item_0");

    super::branch::wait_until("the upstream to be set", || !tracking.actions().is_empty());
    assert_eq!(tracking.actions(), ["set-upstream:topic:origin/main"]);
}

/// Create new on a branch that is not checked out configures that branch,
/// through the same set-only prompt the action bar opens.
#[gpui::test]
fn upstream_create_new_configures_a_branch_not_checked_out(cx: &mut gpui::TestAppContext) {
    let (view, cx, tracking) = open_picker_for_a_branch_not_checked_out(cx);

    click(cx, "upstream_create_new");
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id: RepoId(1),
            remote: "origin".to_string(),
            target: Some(crate::view::branch_ops::NamedUpstream::Configure(
                "topic".to_string()
            )),
        })
    );
    click(cx, "push_upstream_go");

    super::branch::wait_until("the upstream to be set", || !tracking.actions().is_empty());
    assert_eq!(tracking.actions(), ["set-upstream:topic:origin/topic"]);
}

#[gpui::test]
fn upstream_create_new_is_keyboard_reachable(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    // The first branch row starts selected. Up reaches the fixed Create new
    // action above the scrollable remote-branch list.
    simulate_key_press(cx, "up");
    simulate_key_press(cx, "enter");
    redraw(cx);

    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: Some(crate::view::branch_ops::NamedUpstream::Configure(branch)),
        })
    );
}

#[gpui::test]
fn remote_branch_picker_preserves_a_configured_remote_name_containing_slashes(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut repo = tracked_repo(repo_id);
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "forks/alice".to_string(),
        url: None,
        default_branch: None,
    }]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "forks/alice".to_string(),
        name: "main".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
    }]));
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: branch.clone(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: Some(Upstream {
            remote: "forks/alice".to_string(),
            branch: "main".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    let (targets, marked) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = remote_branch_picker::cached(host, &upstream_spec(repo_id, &branch), "");
        (built.payloads.to_vec(), built.marked_index)
    });
    assert_eq!(
        targets,
        vec![RemoteBranchTarget {
            remote: "forks/alice".to_string(),
            branch: "main".to_string(),
        }]
    );
    assert_eq!(marked, Some(0));
}

#[gpui::test]
fn remote_branch_picker_distinguishes_overlapping_remote_names(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut repo = tracked_repo(repo_id);
    repo.remotes = Loadable::Ready(Arc::new(vec![
        Remote {
            name: "team".to_string(),
            url: None,
            default_branch: None,
        },
        Remote {
            name: "team/alice".to_string(),
            url: None,
            default_branch: None,
        },
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![
        RemoteBranch {
            remote: "team".to_string(),
            name: "alice/main".to_string(),
            target: oid("1111111111111111111111111111111111111111"),
        },
        RemoteBranch {
            remote: "team/alice".to_string(),
            name: "main".to_string(),
            target: oid("1111111111111111111111111111111111111111"),
        },
    ]));
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: branch.clone(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: Some(Upstream {
            remote: "team/alice".to_string(),
            branch: "main".to_string(),
        }),
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    let (targets, labels, marked) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = remote_branch_picker::cached(host, &upstream_spec(repo_id, &branch), "");
        (
            built.payloads.to_vec(),
            built
                .items
                .iter()
                .map(|item| item.debug_display_text().to_string())
                .collect::<Vec<_>>(),
            built.marked_index,
        )
    });
    assert_eq!(
        targets,
        vec![
            RemoteBranchTarget {
                remote: "team/alice".to_string(),
                branch: "main".to_string(),
            },
            RemoteBranchTarget {
                remote: "team".to_string(),
                branch: "alice/main".to_string(),
            },
        ],
        "the exact current upstream must be first"
    );
    assert_eq!(labels, vec!["team/alice / main", "team / alice/main"]);
    assert_eq!(marked, Some(0));
}

#[gpui::test]
fn navigating_a_cached_branch_picker_does_not_copy_every_ref(cx: &mut gpui::TestAppContext) {
    use super::super::branch_picker;

    const N: usize = 4096;
    let repo_id = RepoId(1);
    let branch = "feature/current";
    let mut repo = tracked_repo(repo_id);
    repo.remote_branches = Loadable::Ready(Arc::new(
        (0..N)
            .map(|i| RemoteBranch {
                name: format!("topic/{i:04}"),
                remote: "origin".into(),
                target: oid("4444444444444444444444444444444444444444"),
            })
            .collect(),
    ));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::upstream_picker(repo_id, branch.into()),
    );
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let navigate = || {
            let upstream =
                remote_branch_picker::nav_targets(host, &upstream_spec(repo_id, branch), "");
            let checkout = branch_picker::nav_targets(host, "");
            assert_eq!(upstream.len(), N + 1);
            assert_eq!(checkout.len(), N + 1);
            assert!(matches!(
                upstream.get(N),
                Some(RemoteBranchNavTarget::Branch(_))
            ));
            assert!(matches!(
                checkout.get(N),
                Some(branch_picker::BranchPickerNavTarget::RemoteBranch { .. })
            ));
        };
        navigate();
        // Allocation tracking is process-wide. Concurrent tests can
        // inflate a sample, so use the quietest of several warm passes.
        let mut fewest = u64::MAX;
        for _ in 0..5 {
            let (_, metrics) = crate::perf_alloc::measure_allocations(navigate);
            fewest = fewest.min(metrics.alloc_ops);
        }
        assert!(fewest < 200, "{fewest} allocations to navigate one row");
    });
}

#[gpui::test]
fn remote_branch_picker_follows_the_selected_remote_after_a_fetch(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut repo = tracked_repo(repo_id);
    let (view, cx) = open_popover(
        cx,
        repo.clone(),
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );
    let selected = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            let targets =
                remote_branch_picker::nav_targets(host, &upstream_spec(repo_id, &branch), "");
            host.remote_branch_picker_selected_index
                .and_then(|index| targets.get(index))
        })
    };
    simulate_key_press(cx, "down");
    redraw(cx);
    let target = RemoteBranchNavTarget::Branch(RemoteBranchTarget {
        remote: "origin".into(),
        branch: "main".into(),
    });
    assert_eq!(selected(cx), Some(target.clone()));
    let mut after = (**repo.remote_branches.ready().unwrap()).clone();
    after.insert(
        0,
        RemoteBranch {
            remote: "origin".into(),
            name: "added".into(),
            target: oid("4444444444444444444444444444444444444444"),
        },
    );
    repo.remote_branches = Loadable::Ready(Arc::new(after));
    repo.remote_branches_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx);
        });
    });
    redraw(cx);
    assert_eq!(selected(cx), Some(target));
}

#[gpui::test]
fn upstream_selection_cannot_turn_create_into_unlink(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch),
    );
    simulate_key_press(cx, "up");
    let selection = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            host.remote_branch_picker_selected_index
                .filter(|_| host.is_open())
        })
    };
    assert_eq!(selection(cx), Some(0));
    let mut repo = tracked_repo(repo_id);
    repo.branches_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx);
        });
    });
    redraw(cx);
    assert_ne!(
        selection(cx),
        Some(0),
        "Enter must not unlink the new upstream"
    );
}

#[gpui::test]
fn upstream_unlink_is_reachable_from_the_search_box_with_the_keyboard(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, branch),
    );

    // The current upstream starts at index one; Up reaches the fixed unlink
    // row before the remote-branch list.
    simulate_key_press(cx, "up");
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .remote_branch_picker_selected_index
        }),
        Some(0)
    );
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        None,
        "Enter on the keyboard-selected unlink row should close the picker"
    );
}

#[gpui::test]
fn tracked_remote_branch_picker_never_preselects_unlink_while_rows_are_loading(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut loading = tracked_repo(repo_id);
    loading.remote_branches = Loadable::Loading;
    let (view, cx) = open_popover(
        cx,
        loading,
        PopoverKind::upstream_picker(repo_id, branch.clone()),
    );

    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .remote_branch_picker_selected_index
        }),
        None,
        "a destructive fixed action must not become the loading fallback"
    );
    simulate_key_press(cx, "enter");
    assert!(matches!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        Some(PopoverKind::RemoteBranchPicker(_))
    ));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                app_state_with_repo(tracked_repo(repo_id), repo_id),
                cx,
            );
        });
    });
    redraw(cx);
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .remote_branch_picker_selected_index
        }),
        Some(1),
        "once rows arrive, focus should move to the current upstream after Unlink"
    );
}

#[gpui::test]
fn first_push_remote_selector_changes_remote_without_resetting_branch_name(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut repo = tracked_repo(repo_id);
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature/current".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: None,
        },
    );

    assert!(cx.debug_bounds("push_upstream_remote_selector").is_some());
    click(cx, "push_upstream_remote_selector");
    assert!(
        cx.debug_bounds("push_upstream_remote_option_0").is_some(),
        "alphabetically first mirror option should be visible"
    );
    click(cx, "push_upstream_remote_option_0");

    let (kind, branch_text) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        (
            host.popover_kind_for_tests(),
            host.push_upstream_branch_input.read(app).text().to_string(),
        )
    });
    assert_eq!(
        kind,
        Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "mirror".to_string(),
            target: None,
        })
    );
    assert_eq!(branch_text, "feature/current");
}

#[gpui::test]
fn first_push_remote_selector_supports_arrow_and_enter_selection(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let mut repo = tracked_repo(repo_id);
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature/current".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: None,
        },
    );

    // The branch input receives initial focus. Shift+Tab focuses the preceding
    // remote selector; all remaining interaction is keyboard-only.
    simulate_key_press(cx, "shift-tab");
    cx.update(|window, app| {
        assert!(
            view.read(app)
                .popover_host
                .read(app)
                .push_upstream_remote_focus_handle
                .is_focused(window),
            "Shift+Tab from the branch input should focus the remote selector"
        );
    });
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert!(cx.debug_bounds("push_upstream_remote_option_0").is_some());
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .push_upstream_remote_selected_index
        }),
        Some(1),
        "origin is the second item in the sorted remote list"
    );

    simulate_key_press(cx, "down");
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        Some(PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "mirror".to_string(),
            target: None,
        })
    );
}

#[gpui::test]
fn escape_dismisses_set_upstream_prompt_after_a_remote_is_selected(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let mut repo = tracked_repo(repo_id);
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: "feature/current".to_string(),
        target: oid("1111111111111111111111111111111111111111"),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: None,
        },
    );

    simulate_key_press(cx, "shift-tab");
    simulate_key_press(cx, "enter");
    simulate_key_press(cx, "down");
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert!(matches!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        Some(PopoverKind::PushSetUpstreamPrompt { .. })
    ));

    simulate_key_press(cx, "escape");
    redraw(cx);
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        }),
        None,
        "Escape must propagate to the enclosing prompt once the menu is closed"
    );
}

#[gpui::test]
fn first_push_with_one_remote_keeps_a_static_remote_label(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let mut repo = tracked_repo(repo_id);
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".to_string(),
        url: None,
        default_branch: None,
    }]));
    let (_view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            target: None,
        },
    );

    assert!(cx.debug_bounds("push_upstream_remote_static").is_some());
    assert!(cx.debug_bounds("push_upstream_remote_selector").is_none());
}

#[gpui::test]
fn remote_branch_picker_empty_search_requires_navigation_before_unlink(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, "feature/current".to_string()),
    );
    cx.update(|_window, app| {
        let input = view
            .read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .clone()
            .unwrap();
        input.update(app, |input, cx| input.set_text("no-matching-branch", cx));
    });
    redraw(cx);
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert!(
        matches!(
            cx.update(|_window, app| view
                .read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()),
            Some(PopoverKind::RemoteBranchPicker(_))
        ),
        "Enter after an unsuccessful search must leave the picker open"
    );
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .remote_branch_picker_selected_index),
        None
    );
    simulate_key_press(cx, "up");
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .remote_branch_picker_selected_index),
        Some(0)
    );
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()),
        None
    );
}

#[gpui::test]
fn selecting_search_text_cannot_activate_unlink_on_release(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::upstream_picker(repo_id, "feature/current".to_string()),
    );
    let input = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .clone()
            .unwrap()
    });
    cx.update(|_, app| input.update(app, |input, cx| input.set_text("feature", cx)));
    redraw(cx);
    let start = cx.update(|_, app| input.read(app).hotspot_bounds(&(0..3)).unwrap().center());
    let end = cx.debug_bounds("upstream_unlink").unwrap().center();
    cx.simulate_mouse_down(start, gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_move(
        end,
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::default());
    redraw(cx);
    cx.update(|_, app| {
        assert!(
            view.read(app).popover_host.read(app).is_open(),
            "a text selection must not unlink and dismiss the picker"
        );
        assert!(
            view.read(app)
                .state
                .repos
                .iter()
                .all(|repo| repo.local_actions_in_flight == 0)
        );
    });
}

fn pull_spec(repo_id: RepoId) -> RemoteBranchPickerSpec {
    RemoteBranchPickerSpec {
        repo_id,
        branch: "feature/current".to_string(),
        purpose: RemoteBranchPurpose::PullIntoCurrent,
    }
}

fn pull_picker(repo_id: RepoId) -> PopoverKind {
    PopoverKind::pull_into_current_picker(repo_id, "feature/current".to_string())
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

fn set_pull_query(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    query: &str,
) {
    cx.update(|_window, app| {
        let input = view
            .read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .clone()
            .unwrap();
        input.update(app, |input, cx| input.set_text(query, cx));
    });
    redraw(cx);
}

/// Opens the Pull picker on `repo`, whose commands run on the returned fake.
fn open_pull_picker(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
) -> (
    gpui::Entity<GitCometView>,
    &mut gpui::VisualTestContext,
    Arc<super::branch::TrackingRepo>,
) {
    let repo_id = repo.id;
    let tracking = Arc::new(super::branch::TrackingRepo::new(repo.spec.workdir.clone()));
    let state = app_state_with_repo(repo.clone(), repo_id);
    let (view, cx) = open_popover(cx, repo, pull_picker(repo_id));
    cx.update(|_window, app| {
        let store = &view.read(app).store;
        store.replace_snapshot_for_test(state);
        store.insert_repo_for_test(repo_id, tracking.clone());
    });
    (view, cx, tracking)
}

/// The Pull picker lists every live remote branch in backend order, the
/// upstream included and unmarked, with no Create or Unlink action and no row
/// selected.
#[gpui::test]
fn pull_picker_lists_remote_branches_without_upstream_actions(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(cx, tracked_repo(repo_id), pull_picker(repo_id));

    let (targets, marked, nav, selected) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = remote_branch_picker::cached(host, &pull_spec(repo_id), "");
        let nav = remote_branch_picker::nav_targets(host, &pull_spec(repo_id), "");
        (
            built.payloads.to_vec(),
            built.marked_index,
            (nav.len(), nav.get(0)),
            host.remote_branch_picker_selected_index,
        )
    });
    let origin_main = RemoteBranchTarget {
        remote: "origin".to_string(),
        branch: "main".to_string(),
    };
    assert_eq!(
        targets,
        [
            origin_main.clone(),
            RemoteBranchTarget {
                remote: "mirror".to_string(),
                branch: "feature/current".to_string(),
            },
        ]
    );
    assert_eq!(marked, None);
    assert_eq!(nav, (2, Some(RemoteBranchNavTarget::Branch(origin_main))));
    assert_eq!(selected, None);
    assert!(cx.debug_bounds("upstream_unlink").is_none());
    assert!(cx.debug_bounds("upstream_create_new").is_none());
}

/// Rows that load after the picker opened still get a selection, so typing
/// a query and pressing Enter pulls its first match.
#[gpui::test]
fn pull_picker_pulls_the_first_match_of_rows_that_load_late(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let loaded = tracked_repo(repo_id);
    let mut loading = loaded.clone();
    loading.remote_branches = Loadable::Loading;
    let (view, cx, tracking) = open_pull_picker(cx, loading);
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .remote_branch_picker_selected_index),
        None
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(loaded, repo_id), cx);
        });
    });
    redraw(cx);
    set_pull_query(&view, cx, "feature");
    simulate_key_press(cx, "enter");

    super::branch::wait_until("the pull to run", || !tracking.actions().is_empty());
    assert_eq!(tracking.actions(), ["pull-branch:mirror/feature/current"]);
    assert_eq!(popover_kind(&view, cx), None);
}

/// A pull lands in the checked-out branch, so checking out another one
/// closes the picker before it can pull into the wrong branch.
#[gpui::test]
fn pull_picker_closes_when_another_branch_is_checked_out(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let repo = tracked_repo(repo_id);
    let (view, cx) = open_popover(cx, repo.clone(), pull_picker(repo_id));
    let mut moved = repo.clone();
    moved.head_branch = Loadable::Ready("main".to_string());
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    redraw(cx);
    assert_eq!(popover_kind(&view, cx), Some(pull_picker(repo_id)));

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            push_test_state(this, app_state_with_repo(moved, repo_id), cx);
        });
    });
    redraw(cx);
    assert_eq!(popover_kind(&view, cx), None);
}

/// Pulling needs a working tree; setting an upstream does not.
#[gpui::test]
fn bare_repository_closes_the_pull_picker_but_not_the_upstream_picker(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut bare = tracked_repo(repo_id);
    bare.repository_mode = Some(gitcomet_core::domain::RepositoryMode::Bare);
    for (kind, stays_open) in [
        (pull_picker(repo_id), false),
        (
            PopoverKind::upstream_picker(repo_id, "feature/current".to_string()),
            true,
        ),
    ] {
        let (view, cx) = open_popover(cx, tracked_repo(repo_id), kind.clone());
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                push_test_state(this, app_state_with_repo(bare.clone(), repo_id), cx);
            });
        });
        redraw(cx);
        assert_eq!(
            popover_kind(&view, cx),
            stays_open.then_some(kind),
            "bare repository"
        );
    }
}

/// A pick whose remote branch vanished closes the picker with a warning and
/// runs nothing.
#[gpui::test]
fn pull_picker_explains_a_remote_branch_that_vanished(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx, tracking) = open_pull_picker(cx, tracked_repo(repo_id));

    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            remote_branch_picker::activate(
                host,
                &pull_spec(repo_id),
                RemoteBranchNavTarget::Branch(RemoteBranchTarget {
                    remote: "origin".to_string(),
                    branch: "gone".to_string(),
                }),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    assert_eq!(popover_kind(&view, cx), None);
    let toasts = cx.update(|_, app| view.read(app).toast_host.read(app).toasts_for_tests(app));
    assert!(
        toasts
            .iter()
            .any(|(kind, message)| *kind == components::ToastKind::Warning
                && message == "The remote branch no longer exists."),
        "{toasts:?}"
    );
    assert!(tracking.actions().is_empty());
}

fn pull_from_entry(
    view: &gpui::Entity<GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo: RepoState,
) -> (Option<SharedString>, ContextMenuAction) {
    let state = app_state_with_repo(repo, RepoId(1));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.state = state;
                let model = host
                    .context_menu_model(&PopoverKind::PullPicker, cx)
                    .expect("pull menu model");
                model
                    .items
                    .into_iter()
                    .find_map(|item| match item {
                        ContextMenuItem::Entry {
                            label,
                            disabled_reason,
                            action,
                            ..
                        } if label.as_ref() == "Pull from remote branch…" => {
                            Some((disabled_reason, *action))
                        }
                        _ => None,
                    })
                    .expect("Pull from remote branch entry")
            })
        })
    })
}

/// The entry needs no upstream, but does need a checked-out branch.
#[gpui::test]
fn pull_menu_offers_pulling_a_remote_branch_without_an_upstream(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);

    let (disabled, action) = pull_from_entry(&view, cx, untracked_repo(repo_id));
    assert_eq!(disabled, None);
    assert!(
        matches!(&action, ContextMenuAction::OpenPopover { kind } if *kind == pull_picker(repo_id)),
        "the entry opens the Pull picker for the checked-out branch"
    );

    let mut detached = untracked_repo(repo_id);
    detached.head_branch = Loadable::Ready("HEAD".to_string());
    let (disabled, _) = pull_from_entry(&view, cx, detached);
    assert_eq!(
        disabled.as_ref().map(|reason| reason.as_ref()),
        Some("HEAD is detached — check out a branch first")
    );

    let mut loading = untracked_repo(repo_id);
    loading.head_branch = Loadable::Loading;
    let (disabled, _) = pull_from_entry(&view, cx, loading);
    assert_eq!(
        disabled.as_ref().map(|reason| reason.as_ref()),
        Some(crate::view::mod_helpers::REPOSITORY_LOADING_REASON),
        "while HEAD loads the entry stays in place, disabled with the loading reason"
    );
}

/// Against a real repository: the Pull menu's entry and the picker merge
/// origin/dev into the checked-out main without checking dev out.
#[gpui::test]
fn pull_from_remote_branch_merges_it_into_the_checked_out_branch(cx: &mut gpui::TestAppContext) {
    use crate::test_support::git;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let origin = root.join("origin.git");
    let work = root.join("work");
    let other = root.join("other");
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(root, &["init", "-q", "-b", "main", "work"]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["config", "user.email", "test@example.com"]);
    std::fs::write(work.join("a.txt"), "base\n").unwrap();
    git(&work, &["add", "a.txt"]);
    git(&work, &["commit", "-qm", "base"]);
    git(
        &work,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&work, &["push", "-q", "-u", "origin", "main"]);
    git(root, &["clone", "-q", origin.to_str().unwrap(), "other"]);
    git(&other, &["config", "user.name", "Test"]);
    git(&other, &["config", "user.email", "test@example.com"]);
    git(&other, &["switch", "-q", "-c", "dev"]);
    std::fs::write(other.join("dev.txt"), "dev\n").unwrap();
    git(&other, &["add", "dev.txt"]);
    git(&other, &["commit", "-qm", "dev work"]);
    git(&other, &["push", "-q", "origin", "dev"]);
    git(&work, &["fetch", "-q", "origin"]);

    let (store, events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    store.disable_repo_monitors_for_test();
    store.dispatch(Msg::OpenRepo(work.clone()));
    // The picker lists a branch once its remote has loaded too.
    let loaded = |state: &AppState| {
        state.repos.iter().any(|repo| {
            repo.remote_branch("origin", "dev").is_some()
                && repo.remotes.ready().is_some()
                && repo.status.ready().is_some()
                && repo.head_branch.ready().is_some()
                && repo.branches.ready().is_some()
        })
    };
    super::branch::wait_until("origin/dev to load in the store", || {
        loaded(&store.snapshot())
    });
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    cx.update(|_window, app| crate::app::bind_text_input_keys_for_test(app));
    super::branch::wait_until("origin/dev to reach the view", || {
        cx.run_until_parked();
        cx.update(|_window, app| loaded(&view.read(app).popover_host.read(app).state))
    });

    let action = cx.update(|_window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            let model = host
                .context_menu_model(&PopoverKind::PullPicker, cx)
                .unwrap();
            model
                .items
                .into_iter()
                .find_map(|item| match item {
                    ContextMenuItem::Entry {
                        label,
                        disabled_reason,
                        action,
                        ..
                    } if label.as_ref() == "Pull from remote branch…" => {
                        Some((disabled_reason, *action))
                    }
                    _ => None,
                })
                .expect("Pull from remote branch entry")
        })
    });
    let (disabled, action) = action;
    assert_eq!(disabled, None, "Pull from remote branch is enabled");
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(action, window, cx);
        });
    });
    redraw(cx);
    set_pull_query(&view, cx, "dev");
    simulate_key_press(cx, "enter");

    super::branch::wait_until("the pull to finish", || {
        cx.run_until_parked();
        !store.snapshot().repos[0].feedback.command_log.is_empty()
    });
    let pull = store.snapshot().repos[0]
        .feedback
        .command_log
        .last()
        .cloned();
    assert!(pull.as_ref().is_some_and(|entry| entry.ok), "{pull:?}");
    assert!(git(&work, &["log", "--format=%s", "main"]).starts_with(b"dev work\n"));
    assert_eq!(
        git(&work, &["rev-parse", "--abbrev-ref", "HEAD"]),
        b"main\n"
    );
    let contents = std::fs::read_to_string(work.join("dev.txt")).unwrap();
    assert_eq!(contents.replace("\r\n", "\n"), "dev\n");
    assert!(git(&work, &["status", "--porcelain"]).is_empty());
}

/// The sidebar's "Pull into current" runs the same pull, behind the same gate.
#[gpui::test]
fn sidebar_pull_into_current_refuses_a_detached_head(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let pull_entry_disabled = |cx: &mut gpui::VisualTestContext, repo: RepoState| {
        let state = app_state_with_repo(repo, repo_id);
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.state = state;
                    host.context_menu_model(
                        &PopoverKind::BranchMenu {
                            repo_id,
                            target: BranchMenuTarget::remote("origin", "main"),
                        },
                        cx,
                    )
                    .expect("branch menu model")
                    .items
                    .into_iter()
                    .find_map(|item| match item {
                        ContextMenuItem::Entry {
                            label,
                            disabled_reason,
                            ..
                        } if label.as_ref() == "Pull into current" => Some(disabled_reason),
                        _ => None,
                    })
                    .expect("Pull into current entry")
                })
            })
        })
    };

    assert_eq!(pull_entry_disabled(cx, untracked_repo(repo_id)), None);
    let mut detached = untracked_repo(repo_id);
    detached.head_branch = Loadable::Ready("HEAD".to_string());
    assert_eq!(
        pull_entry_disabled(cx, detached)
            .as_ref()
            .map(|reason| reason.as_ref()),
        Some("HEAD is detached — check out a branch first")
    );
}

/// Enter before any query pulls nothing, so a stray key cannot merge whichever
/// branch happens to be listed first; once a query is typed, Enter pulls its
/// first match.
#[gpui::test]
fn pull_picker_enter_before_a_query_pulls_nothing(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx, tracking) = open_pull_picker(cx, tracked_repo(repo_id));

    simulate_key_press(cx, "enter");
    cx.run_until_parked();
    redraw(cx);
    assert!(tracking.actions().is_empty());
    assert_eq!(popover_kind(&view, cx), Some(pull_picker(repo_id)));

    set_pull_query(&view, cx, "main");
    simulate_key_press(cx, "enter");
    super::branch::wait_until("the pull to run", || !tracking.actions().is_empty());
    assert_eq!(tracking.actions(), ["pull-branch:origin/main"]);
}

/// The picker replaces the Pull menu at the same place, dropping from the
/// toolbar button that opened the menu rather than from the menu's corner.
#[gpui::test]
fn pull_picker_opens_from_the_pull_menus_invoker(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let button = gpui::Bounds::new(
        gpui::point(gpui::px(440.0), gpui::px(96.0)),
        gpui::size(gpui::px(100.0), gpui::px(28.0)),
    );
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            push_test_state(
                this,
                app_state_with_repo(untracked_repo(repo_id), repo_id),
                cx,
            );
        });
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.open_popover_for_bounds(PopoverKind::PullPicker, button, window, cx);
        });
    });
    let (_, action) = pull_from_entry(&view, cx, untracked_repo(repo_id));
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(action, window, cx);
        });
    });

    let (kind, anchor) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        (host.popover_kind_for_tests(), host.popover_anchor.clone())
    });
    assert_eq!(kind, Some(pull_picker(repo_id)));
    assert!(
        matches!(anchor, Some(PopoverAnchor::Bounds(bounds)) if bounds == button),
        "{anchor:?}"
    );
}

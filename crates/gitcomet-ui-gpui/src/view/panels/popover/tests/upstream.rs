use super::super::host::upstream_prompt_submission;
use super::super::upstream_picker::{self, UpstreamNavTarget, UpstreamTarget};
use super::*;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state};
use crate::view::test_support::{push_test_state, redraw};
use gitcomet_core::domain::{Branch, CommitId, Remote, RemoteBranch, Upstream};
use gitcomet_state::model::{Loadable, RepoId, RepoState};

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
    }]));
    repo.remotes = Loadable::Ready(Arc::new(vec![
        Remote {
            name: "origin".to_string(),
            url: None,
        },
        Remote {
            name: "mirror".to_string(),
            url: None,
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
    }]));
    repo
}

#[gpui::test]
fn upstream_unlink_tooltip_works_while_the_picker_is_open(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: "feature/current".into(),
        },
    );
    let center = cx.debug_bounds("upstream_unlink").unwrap().center();
    cx.simulate_mouse_move(center, None, gpui::Modifiers::default());
    crate::view::test_support::wait_for_native_tooltip(cx);
    cx.update(|_, app| {
        assert!(crate::view::tooltip::tooltips_suppressed_by_overlay(app));
        assert_eq!(
            view.read(app).tooltip_text_for_test(app).as_deref(),
            Some("Unlink upstream branch")
        );
    });
    cx.simulate_mouse_move(
        gpui::point(gpui::px(5.0), gpui::px(5.0)),
        None,
        gpui::Modifiers::default(),
    );
    redraw(cx);
    cx.update(|_, app| assert!(view.read(app).tooltip_text_for_test(app).is_none()));
}

fn open_popover(
    cx: &mut gpui::TestAppContext,
    repo: RepoState,
    kind: PopoverKind,
) -> (gpui::Entity<GitCometView>, &mut gpui::VisualTestContext) {
    let repo_id = repo.id;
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
fn upstream_picker_lists_live_remote_branches_and_marks_current(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    let (targets, marked, first_section) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = upstream_picker::cached(host, repo_id, &branch, "");
        (
            built.payloads.to_vec(),
            built.marked_index,
            built.items[0].section_label().cloned(),
        )
    });
    assert_eq!(
        targets,
        vec![UpstreamTarget {
            remote: "origin".into(),
            branch: "main".into()
        }]
    );
    assert_eq!(marked, None);
    assert_eq!(first_section.as_deref(), Some("Remote Branches"));
    let pinned = cx
        .debug_bounds("upstream_current_row")
        .expect("pinned upstream");
    let unlink = cx.debug_bounds("upstream_unlink").expect("unlink button");
    let first_branch = cx
        .debug_bounds("picker_prompt_item_0")
        .expect("remote branch row");
    assert!(pinned.bottom() < first_branch.top());
    assert!(
        unlink.left() > pinned.center().x,
        "unlink is at the right end of the pinned row"
    );
}

#[gpui::test]
fn upstream_picker_filters_by_full_remote_branch_name(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    let targets = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        upstream_picker::nav_targets(host, repo_id, &branch, "mirror/feature")
    });
    assert_eq!(
        targets,
        vec![UpstreamNavTarget::Branch(UpstreamTarget {
            remote: "mirror".to_string(),
            branch: "feature/current".to_string(),
        }),],
        "the pinned current upstream stays visible while candidates are filtered"
    );
}

#[gpui::test]
fn untracked_upstream_picker_offers_create_new_instead_of_unlink(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    let targets = cx.update(|_window, app| {
        upstream_picker::nav_targets(view.read(app).popover_host.read(app), repo_id, &branch, "")
    });
    assert_eq!(targets.first(), Some(&UpstreamNavTarget::CreateNew));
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
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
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
            configure_only_for: Some(branch.clone()),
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
        configure_only_for: Some("feature/current".to_string()),
    };

    let message =
        upstream_prompt_submission(&kind, "mirror".to_string(), "review/current".to_string())
            .expect("upstream prompt submission");
    assert!(matches!(
        message,
        Msg::SetUpstreamBranch {
            repo_id: RepoId(1),
            branch,
            upstream: Upstream { remote, branch: remote_branch },
        } if branch == "feature/current"
            && remote == "mirror"
            && remote_branch == "review/current"
    ));
}

#[gpui::test]
fn upstream_create_new_is_keyboard_reachable(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let (view, cx) = open_popover(
        cx,
        untracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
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
            configure_only_for: Some(branch),
        })
    );
}

#[gpui::test]
fn upstream_picker_preserves_a_configured_remote_name_containing_slashes(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut repo = tracked_repo(repo_id);
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "forks/alice".to_string(),
        url: None,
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
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    let (targets, marked) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = upstream_picker::cached(host, repo_id, &branch, "");
        (built.payloads.to_vec(), built.marked_index)
    });
    assert!(
        targets.is_empty(),
        "current upstream is excluded from candidates"
    );
    assert_eq!(marked, None);
    assert_eq!(
        cx.update(|_window, app| {
            upstream_picker::nav_targets(
                view.read(app).popover_host.read(app),
                repo_id,
                &branch,
                "",
            )
        }),
        vec![UpstreamNavTarget::Branch(UpstreamTarget {
            remote: "forks/alice".into(),
            branch: "main".into()
        })]
    );
    assert!(cx.debug_bounds("upstream_current_row").is_some());
}

#[gpui::test]
fn upstream_picker_distinguishes_overlapping_remote_names(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut repo = tracked_repo(repo_id);
    repo.remotes = Loadable::Ready(Arc::new(vec![
        Remote {
            name: "team".to_string(),
            url: None,
        },
        Remote {
            name: "team/alice".to_string(),
            url: None,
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
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    let (targets, labels, marked) = cx.update(|_window, app| {
        let host = view.read(app).popover_host.read(app);
        let built = upstream_picker::cached(host, repo_id, &branch, "");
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
        vec![UpstreamTarget {
            remote: "team".into(),
            branch: "alice/main".into()
        }]
    );
    assert_eq!(labels, vec!["team / alice/main"]);
    assert_eq!(marked, None);
    assert_eq!(
        cx.update(|_window, app| {
            upstream_picker::nav_targets(
                view.read(app).popover_host.read(app),
                repo_id,
                &branch,
                "",
            )
        })[0],
        UpstreamNavTarget::Branch(UpstreamTarget {
            remote: "team/alice".into(),
            branch: "main".into()
        })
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
        PopoverKind::UpstreamPicker { repo_id, branch },
    );

    // Tab from the search visits Sort, then the pinned row's Unlink button.
    simulate_key_press(cx, "tab");
    simulate_key_press(cx, "tab");
    assert_eq!(
        cx.update(|window, app| window.focused(app)),
        Some(cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .upstream_unlink_focus_handle
                .clone()
        }))
    );
    assert_eq!(
        cx.update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .upstream_picker_selected_index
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
        "Enter on the focused unlink button should close the picker"
    );
}

#[gpui::test]
fn tracked_upstream_picker_pins_current_while_remote_rows_are_loading(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let branch = "feature/current".to_string();
    let mut loading = tracked_repo(repo_id);
    loading.remote_branches = Loadable::Loading;
    let (view, cx) = open_popover(
        cx,
        loading,
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: branch.clone(),
        },
    );

    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .upstream_picker_selected_index),
        Some(0)
    );
    assert!(cx.debug_bounds("upstream_current_row").is_some());
    assert!(cx.debug_bounds("upstream_unlink").is_some());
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
                .upstream_picker_selected_index
        }),
        Some(0),
        "loading candidates must not move selection off the pinned current upstream"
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
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            configure_only_for: None,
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
            configure_only_for: None,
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
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            configure_only_for: None,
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
            configure_only_for: None,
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
    }]));
    let (view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            configure_only_for: None,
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
    }]));
    let (_view, cx) = open_popover(
        cx,
        repo,
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote: "origin".to_string(),
            configure_only_for: None,
        },
    );

    assert!(cx.debug_bounds("push_upstream_remote_static").is_some());
    assert!(cx.debug_bounds("push_upstream_remote_selector").is_none());
}

#[gpui::test]
fn upstream_picker_empty_search_keeps_pinned_row_without_preselecting_it(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: "feature/current".to_string(),
        },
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
            Some(PopoverKind::UpstreamPicker { .. })
        ),
        "Enter after an unsuccessful search must leave the picker open"
    );
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .upstream_picker_selected_index),
        None
    );
    simulate_key_press(cx, "up");
    assert_eq!(
        cx.update(|_window, app| view
            .read(app)
            .popover_host
            .read(app)
            .upstream_picker_selected_index),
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
    let _guard = crate::test_support::lock_visual_test();
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        tracked_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: "feature/current".to_string(),
        },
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

fn sortable_repo(repo_id: RepoId) -> RepoState {
    use gitcomet_core::domain::RefMetadata;
    let mut repo = tracked_repo(repo_id);
    let Loadable::Ready(remote_branches) = &mut repo.remote_branches else {
        panic!("remote branches");
    };
    Arc::make_mut(remote_branches).extend([
        RemoteBranch {
            remote: "mirror".into(),
            name: "zulu".into(),
            target: oid("z"),
        },
        RemoteBranch {
            remote: "mirror".into(),
            name: "Alpha".into(),
            target: oid("a"),
        },
        RemoteBranch {
            remote: "mirror".into(),
            name: "missing".into(),
            target: oid("m"),
        },
    ]);
    let Loadable::Ready(branches) = &mut repo.branches else {
        panic!("local branches");
    };
    Arc::make_mut(branches).extend(["zulu", "Alpha", "missing"].map(|name| Branch {
        name: name.into(),
        target: oid(name),
        upstream: None,
        divergence: None,
    }));
    repo.ref_metadata = Loadable::Ready(Arc::new(
        [
            (
                "mirror/zulu".into(),
                RefMetadata {
                    author: "Zed".into(),
                    committed_at: 300,
                    summary: "Recent commit".into(),
                },
            ),
            (
                "mirror/Alpha".into(),
                RefMetadata {
                    author: "Ada".into(),
                    committed_at: 200,
                    summary: "Older commit".into(),
                },
            ),
            (
                "origin/main".into(),
                RefMetadata {
                    author: "Author".into(),
                    committed_at: 100,
                    summary: "Oldest commit".into(),
                },
            ),
        ]
        .into_iter()
        .collect(),
    ));
    let Loadable::Ready(metadata) = &mut repo.ref_metadata else {
        panic!("metadata");
    };
    for (name, date) in [("zulu", 300), ("Alpha", 200), ("feature/current", 100)] {
        Arc::make_mut(metadata).insert(
            name.into(),
            RefMetadata {
                author: "Author".into(),
                committed_at: date,
                summary: name.into(),
            },
        );
    }
    repo
}

#[gpui::test]
fn branch_sort_menu_updates_upstream_and_preserves_filtered_order(cx: &mut gpui::TestAppContext) {
    use super::super::branch_picker_sort::BranchPickerSort;
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        sortable_repo(repo_id),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: "feature/current".into(),
        },
    );
    let names = |cx: &mut gpui::VisualTestContext, query: &str| {
        cx.update(|_, app| {
            upstream_picker::cached(
                view.read(app).popover_host.read(app),
                repo_id,
                "feature/current",
                query,
            )
            .filtered_payloads()
            .iter()
            .map(|target| format!("{}/{}", target.remote, target.branch))
            .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        names(cx, ""),
        [
            "mirror/zulu",
            "mirror/Alpha",
            "origin/main",
            "mirror/missing"
        ]
    );
    click(cx, "branch_picker_sort_button");
    assert!(cx.debug_bounds("upstream_current_row").is_some());
    assert_eq!(
        cx.update(|_, app| upstream_picker::nav_targets(
            view.read(app).popover_host.read(app),
            repo_id,
            "feature/current",
            ""
        )),
        BranchPickerSort::ALL
            .into_iter()
            .map(UpstreamNavTarget::Sort)
            .collect::<Vec<_>>()
    );
    simulate_key_press(cx, "down");
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(
        names(cx, ""),
        [
            "mirror/Alpha",
            "mirror/missing",
            "mirror/zulu",
            "origin/main"
        ]
    );
    assert!(cx.debug_bounds("picker_prompt_item_0").is_some());
    cx.update(|_, app| {
        let input = view
            .read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .clone()
            .unwrap();
        input.update(app, |input, cx| input.set_text("mirror", cx));
    });
    redraw(cx);
    assert_eq!(
        names(cx, "mirror"),
        ["mirror/Alpha", "mirror/missing", "mirror/zulu"]
    );
    assert!(cx.debug_bounds("upstream_current_row").is_some());
    click(cx, "branch_picker_sort_button");
    click(cx, "branch_picker_sort_option_2");
    assert_eq!(
        names(cx, "mirror"),
        ["mirror/zulu", "mirror/missing", "mirror/Alpha"]
    );
    click(cx, "branch_picker_sort_button");
    simulate_key_press(cx, "escape");
    redraw(cx);
    assert!(!cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .branch_picker_sort_menu_open
    }));
    // Descending order puts origin/main at source index zero; the filter hides
    // it, so the first visible mirror branch has source index one.
    assert!(cx.debug_bounds("picker_prompt_item_1").is_some());
    click(cx, "branch_picker_sort_button");
    cx.update(|window, app| {
        let input = view
            .read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .as_ref()
            .unwrap()
            .read(app);
        assert_eq!(window.focused(app), Some(input.focus_handle()));
    });
    cx.simulate_input("x");
    cx.run_until_parked();
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .remote_picker_search_input
            .as_ref()
            .unwrap()
            .read(app)
            .text()
            .to_owned()),
        "mirrorx"
    );
    assert!(!cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .branch_picker_sort_menu_open
    }));
    assert!(cx.debug_bounds("upstream_current_row").is_some());
}

#[gpui::test]
fn branch_sort_metadata_refresh_preserves_selected_upstream_identity(
    cx: &mut gpui::TestAppContext,
) {
    let repo_id = RepoId(1);
    let mut repo = sortable_repo(repo_id);
    let (view, cx) = open_popover(
        cx,
        repo.clone(),
        PopoverKind::UpstreamPicker {
            repo_id,
            branch: "feature/current".into(),
        },
    );
    simulate_key_press(cx, "down");
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .upstream_picker_selected_index),
        Some(1)
    );
    let Loadable::Ready(metadata) = &mut repo.ref_metadata else {
        panic!("ref metadata");
    };
    let metadata = Arc::make_mut(metadata);
    metadata.get_mut("mirror/zulu").unwrap().committed_at = 50;
    repo.ref_metadata_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx)
        })
    });
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| {
            let host = view.read(app).popover_host.read(app);
            upstream_picker::nav_targets(host, repo_id, "feature/current", "")
                [host.upstream_picker_selected_index.unwrap()]
            .clone()
        }),
        UpstreamNavTarget::Branch(UpstreamTarget {
            remote: "mirror".into(),
            branch: "zulu".into()
        })
    );
}

#[test]
fn shared_branch_sort_persists_across_processes_wrapper() {
    if std::env::var_os("GITCOMET_SESSION_FILE").is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    for restored in [false, true] {
        let result = gitcomet_core::process::background_command(std::env::current_exe().unwrap())
            .arg("shared_branch_sort_persists_subprocess")
            .arg("--nocapture")
            .env("GITCOMET_SESSION_FILE", &path)
            .env(
                "BRANCH_SORT_TEST_RESTORED",
                if restored { "1" } else { "0" },
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[gpui::test]
fn shared_branch_sort_persists_subprocess(cx: &mut gpui::TestAppContext) {
    use super::super::branch_picker_sort::BranchPickerSort;
    if std::env::var_os("GITCOMET_SESSION_FILE").is_none() {
        return;
    }
    let repo_id = RepoId(1);
    let (view, cx) = open_popover(
        cx,
        sortable_repo(repo_id),
        PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Checkout,
        },
    );
    let restored = std::env::var("BRANCH_SORT_TEST_RESTORED").unwrap() == "1";
    assert_eq!(
        cx.update(|_, app| view.read(app).popover_host.read(app).branch_picker_sort),
        if restored {
            BranchPickerSort::NameDescending
        } else {
            BranchPickerSort::Recent
        }
    );
    click(cx, "branch_picker_sort_button");
    click(cx, "branch_picker_sort_option_2");
    assert_eq!(
        gitcomet_state::session::load()
            .branch_picker_sort
            .as_deref(),
        Some("name_descending")
    );
    let other_id = RepoId(2);
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            push_test_state(
                view,
                app_state_with_repo(sortable_repo(other_id), other_id),
                cx,
            );
            view.popover_host.update(cx, |host, cx| {
                host.open_popover_at(
                    PopoverKind::UpstreamPicker {
                        repo_id: other_id,
                        branch: "feature/current".into(),
                    },
                    gpui::point(gpui::px(160.0), gpui::px(72.0)),
                    window,
                    cx,
                );
            });
        })
    });
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| view.read(app).popover_host.read(app).branch_picker_sort),
        BranchPickerSort::NameDescending
    );
    click(cx, "branch_picker_sort_button");
    assert!(cx.debug_bounds("branch_picker_sort_option_2").is_some());
}

#[gpui::test]
fn branch_sort_checkout_keeps_sections_markers_and_create_row(cx: &mut gpui::TestAppContext) {
    use super::super::branch_picker::{self, BranchPickerNavTarget};
    let (view, cx) = open_popover(
        cx,
        sortable_repo(RepoId(1)),
        PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Checkout,
        },
    );
    let local_names = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            branch_picker::cached(view.read(app).popover_host.read(app), "")
                .payloads
                .iter()
                .filter_map(|row| {
                    if let BranchPickerNavTarget::Ref(name) = row {
                        Some(name.clone())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        local_names(cx),
        ["zulu", "Alpha", "feature/current", "missing"]
    );
    assert_eq!(
        cx.update(
            |_, app| branch_picker::cached(view.read(app).popover_host.read(app), "").marked_index
        ),
        Some(2)
    );
    simulate_key_press(cx, "tab");
    simulate_key_press(cx, "space");
    redraw(cx);
    assert!(cx.debug_bounds("branch_picker_sort_option_0").is_some());
    simulate_key_press(cx, "down");
    simulate_key_press(cx, "enter");
    redraw(cx);
    assert_eq!(
        local_names(cx),
        ["Alpha", "feature/current", "missing", "zulu"]
    );
    click(cx, "branch_picker_sort_button");
    click(cx, "branch_picker_sort_option_2");
    assert_eq!(
        local_names(cx),
        ["zulu", "missing", "feature/current", "Alpha"]
    );
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let rows = branch_picker::cached(host, "");
        assert_eq!(
            rows.items[0].section_label().map(|label| label.as_ref()),
            Some("Local Branches")
        );
        assert_eq!(
            rows.items[4].section_label().map(|label| label.as_ref()),
            Some("Remote Branches")
        );
        let filtered = branch_picker::cached(host, "mi").filtered_payloads();
        assert_eq!(
            filtered.first(),
            Some(&BranchPickerNavTarget::Ref("missing".into()))
        );
        assert_eq!(
            filtered.last(),
            Some(&BranchPickerNavTarget::CreateBranch("mi".into()))
        );
    });
}

#[gpui::test]
fn branch_sort_metadata_refresh_keeps_context_menu_on_its_branch(cx: &mut gpui::TestAppContext) {
    use super::super::{branch_picker::BranchPickerNavTarget, picker_row_menu};
    let repo_id = RepoId(1);
    let mut repo = sortable_repo(repo_id);
    let (view, cx) = open_popover(
        cx,
        repo.clone(),
        PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Checkout,
        },
    );
    cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            picker_row_menu::open(
                host,
                picker_row_menu::PickerRowMenuTarget::Branch {
                    repo_id,
                    row: BranchPickerNavTarget::Ref("zulu".into()),
                },
                0,
                gpui::point(gpui::px(220.0), gpui::px(120.0)),
                cx,
            )
        });
    });
    let Loadable::Ready(metadata) = &mut repo.ref_metadata else {
        panic!("metadata");
    };
    Arc::make_mut(metadata)
        .get_mut("zulu")
        .unwrap()
        .committed_at = 50;
    repo.ref_metadata_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx)
        })
    });
    redraw(cx);
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .picker_row_menu
            .as_ref()
            .unwrap()
            .display_index),
        2
    );
    simulate_key_press(cx, "escape");
    assert_eq!(
        cx.update(|_, app| view
            .read(app)
            .popover_host
            .read(app)
            .branch_picker_selected_index),
        Some(2)
    );
    click(cx, "branch_picker_sort_button");
    cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            picker_row_menu::open(
                host,
                picker_row_menu::PickerRowMenuTarget::Branch {
                    repo_id,
                    row: BranchPickerNavTarget::Ref("zulu".into()),
                },
                2,
                gpui::point(gpui::px(220.0), gpui::px(120.0)),
                cx,
            )
        });
    });
    assert!(!cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .branch_picker_sort_menu_open
    }));
}

use super::*;
use gitcomet_core::domain::{Branch, Remote, RemoteBranch, RepoSpec, Tag};
use gitcomet_core::tag_push::TagPushMode;

fn ref_repo() -> RepoState {
    let commit = CommitId("0123456789abcdef0123456789abcdef01234567".into());
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "/tmp/combined-refs".into(),
        },
    );
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.head_branch = Loadable::Ready("main".into());
    repo.branches = Loadable::Ready(Arc::new(vec![
        Branch {
            name: "main".into(),
            target: commit.clone(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
        Branch {
            name: "release".into(),
            target: commit.clone(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
    ]));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
        remote: "team/alice".into(),
        name: "release".into(),
        target: commit.clone(),
    }]));
    repo.tags = Loadable::Ready(Arc::new(vec![Tag {
        name: "release".into(),
        target: commit.clone(),
        created: None,
    }]));
    repo.remote_tags = Loadable::Ready(Arc::new(vec![]));
    repo.remotes = Loadable::Ready(Arc::new(vec![Remote {
        name: "origin".into(),
        url: None,
        default_branch: None,
    }]));
    repo
}

#[gpui::test]
fn combined_history_ref_groups_keep_exact_targets_and_toggle_with_keyboard(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo = ref_repo();
    let commit_id = repo.branches.ready().unwrap()[0].target.clone();
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    });
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.state = state.clone();
            this.ui_model.update(cx, |model, cx| model.set_state(state.clone(), cx));
            this.popover_host.update(cx, |host, cx| {
                host.state = state.clone();
                host.open_popover_at(PopoverKind::CommitMenu { repo_id: RepoId(1), commit_id: commit_id.clone(), refs: CommitMenuRefs::All }, point(px(10.0), px(10.0)), window, cx);
                let model = host.context_menu_model(host.popover.as_ref().unwrap(), cx).unwrap();
                let groups = model.items.iter().filter_map(|item| match item {
                    ContextMenuItem::Entry { label, action, .. } if matches!(action.as_ref(), ContextMenuAction::ToggleHistoryRefGroup { .. }) => Some(label.as_ref()), _ => None,
                }).collect::<Vec<_>>();
                assert_eq!(groups, ["Local branch main", "Local branch release", "Remote branch team/alice/release", "Tag release"]);
                host.context_menu_selected_ix = model.items.iter().position(|item| matches!(item, ContextMenuItem::Entry { label, .. } if label == "Local branch release"));
            });
        });
        let _ = window.draw(app);
    });
    simulate_key_press(cx, "right");
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        assert_eq!(
            host.expanded_history_ref,
            Some(HistoryMenuRef::Branch(BranchMenuTarget::local("release")))
        );
    });
    simulate_key_press(cx, "left");
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .popover_host
                .read(app)
                .expanded_history_ref
                .is_none()
        )
    });
    simulate_key_press(cx, "space");
    cx.update(|_, app| {
        assert!(
            view.read(app)
                .popover_host
                .read(app)
                .expanded_history_ref
                .is_some()
        )
    });
    simulate_key_press(cx, "escape");
    cx.update(|_, app| assert!(view.read(app).popover_host.read(app).popover.is_none()));
}

#[gpui::test]
fn refreshing_tags_keeps_compare_on_the_commit_below_an_expanded_branch(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::panels::tests::app_state_with_repo;
    use crate::view::test_support::{push_test_state, redraw};

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.simulate_resize(gpui::size(px(1200.), px(1800.)));
    let mut repo = ref_repo();
    let repo_id = repo.id;
    let commit_id = repo.branches.ready().unwrap()[0].target.clone();
    let tags = std::mem::replace(&mut repo.tags, Loadable::Loading);
    let menu = PopoverKind::CommitMenu {
        repo_id,
        commit_id,
        refs: CommitMenuRefs::All,
    };
    let compare_rows = |model: &ContextMenuModel| {
        model
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| match item {
                ContextMenuItem::Submenu {
                    label: "Compare",
                    menu,
                    ..
                } => Some((ix, menu.entry_labels()[0].to_owned())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo.clone(), repo_id), cx);
        });
    });
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            view.popover_host.update(cx, |host, cx| {
                host.open_popover_at(menu.clone(), point(px(10.), px(10.)), window, cx);
                host.expanded_history_ref =
                    Some(HistoryMenuRef::Branch(BranchMenuTarget::local("release")));
                let rows = compare_rows(&host.context_menu_model(&menu, cx).unwrap());
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].1, "Mark release for comparison");
                assert_eq!(rows[1].1, "Mark 01234567 for comparison");
                host.context_menu_selected_ix = Some(rows[1].0);
            });
        });
    });
    redraw(cx);
    simulate_key_press(cx, "right");
    redraw(cx);
    assert!(
        cx.debug_bounds("context_menu_mark_01234567_for_comparison")
            .is_some()
    );
    let mut tags = tags.ready().unwrap().as_ref().clone();
    tags.push(Tag {
        name: "v2".into(),
        ..tags[0].clone()
    });
    repo.tags = Loadable::Ready(Arc::new(tags));
    repo.tags_rev += 1;
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            push_test_state(view, app_state_with_repo(repo, repo_id), cx);
        });
    });
    redraw(cx);
    cx.update(|_, app| {
        let host = view.read(app).popover_host.read(app);
        let rows = compare_rows(host.submenus.root.as_ref().unwrap());
        assert_eq!(host.context_menu_selected_ix, Some(rows[1].0));
        assert!(host.submenus.expanded(0, rows[1].0));
    });
    assert!(
        cx.debug_bounds("context_menu_mark_01234567_for_comparison")
            .is_some()
    );
}

fn assert_history_menu_dividers(model: &ContextMenuModel) {
    let is_divider = |ix: usize| matches!(model.items[ix], ContextMenuItem::Separator);
    if model.groups.is_empty() {
        let first = model.first_selectable().expect("commit action");
        assert!(is_divider(first - 1));
    }
    for group in &model.groups {
        assert!(!is_divider(group.start - 1));
        assert!(!is_divider(group.end));
    }
}

#[gpui::test]
fn commit_menu_for_one_picked_ref_lists_only_that_ref(cx: &mut gpui::TestAppContext) {
    #[derive(Debug, PartialEq)]
    struct OpenedMenu {
        /// Ref group headers, plus the tags loading/error label.
        groups: Vec<String>,
        /// What the commit section's "Copy branch name" entries copy.
        copied_branch_names: Vec<String>,
        expanded: Option<HistoryMenuRef>,
    }

    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut repo = ref_repo();
    let commit_id = repo.branches.ready().unwrap()[0].target.clone();
    let state_with = |repo: RepoState| {
        Arc::new(AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        })
    };
    let open = |state: Arc<AppState>, refs: CommitMenuRefs, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.state = state.clone();
                this.popover_host.update(cx, |host, cx| {
                    host.state = state.clone();
                    host.open_popover_at(
                        PopoverKind::CommitMenu {
                            repo_id: RepoId(1),
                            commit_id: commit_id.clone(),
                            refs,
                        },
                        point(px(10.0), px(10.0)),
                        window,
                        cx,
                    );
                    let model = host
                        .context_menu_model(host.popover.as_ref().unwrap(), cx)
                        .unwrap();
                    assert_history_menu_dividers(&model);
                    let groups = model
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            ContextMenuItem::Entry { label, action, .. }
                                if matches!(
                                    action.as_ref(),
                                    ContextMenuAction::ToggleHistoryRefGroup { .. }
                                ) =>
                            {
                                Some(label.to_string())
                            }
                            ContextMenuItem::Label(text)
                                if text.as_ref().to_lowercase().contains("tags") =>
                            {
                                Some(text.as_ref().to_string())
                            }
                            _ => None,
                        })
                        .collect();
                    // Expanded groups carry their own "Copy branch name"; skip them.
                    let commit_section = model.groups.last().map_or(0, |group| group.end);
                    let copied_branch_names = model.items[commit_section..]
                        .iter()
                        .filter_map(|item| match item {
                            ContextMenuItem::Entry { label, action, .. }
                                if label.starts_with("Copy branch name") =>
                            {
                                match action.as_ref() {
                                    ContextMenuAction::CopyText {
                                        subject: "Branch name",
                                        text,
                                    } => Some(text.clone()),
                                    _ => None,
                                }
                            }
                            _ => None,
                        })
                        .collect();
                    OpenedMenu {
                        groups,
                        copied_branch_names,
                        expanded: host.expanded_history_ref.clone(),
                    }
                })
            })
        })
    };
    let local_release = HistoryMenuRef::Branch(BranchMenuTarget::local("release"));
    let remote_release = HistoryMenuRef::Branch(BranchMenuTarget::remote("team/alice", "release"));
    let tag_release = HistoryMenuRef::Tag("release".into());

    // Same-named refs of every kind: the pick must match its kind, not its name.
    let state = state_with(repo.clone());
    assert_eq!(
        open(state.clone(), CommitMenuRefs::All, cx),
        OpenedMenu {
            groups: vec![
                "Local branch main".into(),
                "Local branch release".into(),
                "Remote branch team/alice/release".into(),
                "Tag release".into(),
            ],
            copied_branch_names: vec!["main".into(), "release".into()],
            expanded: None,
        }
    );
    assert_eq!(
        open(
            state.clone(),
            CommitMenuRefs::Only(local_release.clone()),
            cx
        ),
        OpenedMenu {
            groups: vec!["Local branch release".into()],
            copied_branch_names: vec!["release".into()],
            expanded: Some(local_release),
        }
    );
    assert_eq!(
        open(
            state.clone(),
            CommitMenuRefs::Only(remote_release.clone()),
            cx
        ),
        OpenedMenu {
            groups: vec!["Remote branch team/alice/release".into()],
            copied_branch_names: vec!["team/alice/release".into()],
            expanded: Some(remote_release),
        }
    );
    assert_eq!(
        open(state.clone(), CommitMenuRefs::Only(tag_release.clone()), cx),
        OpenedMenu {
            groups: vec!["Tag release".into()],
            copied_branch_names: vec![],
            expanded: Some(tag_release.clone()),
        }
    );
    assert_eq!(
        open(state, CommitMenuRefs::Hidden, cx),
        OpenedMenu {
            groups: vec![],
            copied_branch_names: vec![],
            expanded: None,
        }
    );

    // Unloaded tags only concern menus that would list a tag.
    repo.tags = Loadable::Loading;
    let state = state_with(repo);
    assert_eq!(
        open(
            state.clone(),
            CommitMenuRefs::Only(HistoryMenuRef::Branch(BranchMenuTarget::local("main"))),
            cx,
        )
        .groups,
        ["Local branch main"]
    );
    assert_eq!(
        open(state.clone(), CommitMenuRefs::Only(tag_release), cx).groups,
        ["Loading tags…"]
    );
    assert_eq!(
        open(state, CommitMenuRefs::All, cx).groups,
        [
            "Local branch main",
            "Local branch release",
            "Remote branch team/alice/release",
            "Loading tags…"
        ]
    );
}

#[gpui::test]
fn history_ref_submenus_share_the_sidebar_header_surface(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo = ref_repo();
    let commit_id = repo.branches.ready().unwrap()[0].target.clone();
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    });
    cx.simulate_resize(gpui::size(px(1200.0), px(1400.0)));
    let (model, theme) = cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.state = state.clone();
            this.ui_model
                .update(cx, |model, cx| model.set_state(state.clone(), cx));
            this.popover_host.update(cx, |host, cx| {
                host.state = state.clone();
                host.open_popover_at(
                    PopoverKind::CommitMenu {
                        repo_id: RepoId(1),
                        commit_id: commit_id.clone(),
                        refs: CommitMenuRefs::All,
                    },
                    point(px(10.0), px(10.0)),
                    window,
                    cx,
                );
                host.expanded_history_ref =
                    Some(HistoryMenuRef::Branch(BranchMenuTarget::local("release")));
                (
                    host.context_menu_model(host.popover.as_ref().unwrap(), cx)
                        .unwrap(),
                    AppTheme::current(cx),
                )
            })
        })
    });
    crate::view::test_support::redraw(cx);

    // Every ref is a group; only the open one carries its actions with it.
    assert_eq!(model.groups.len(), 4);
    let open = model
        .groups
        .iter()
        .find(|range| range.len() > 1)
        .unwrap()
        .clone();
    assert!(model.groups.iter().filter(|range| range.len() == 1).count() == 3);
    assert_history_menu_dividers(&model);
    assert!(
        model.items[open.clone()]
            .iter()
            .any(|item| matches!(item, ContextMenuItem::Separator))
    );
    let selector = |ix: usize| -> &'static str {
        match &model.items[ix] {
            ContextMenuItem::Entry { label, .. } => model
                .entry_debug_selectors
                .get(&ix)
                .map(|selector| selector.to_string())
                .unwrap_or_else(|| super::context_menu::context_menu_entry_debug_selector(label))
                .leak(),
            _ => panic!("row {ix} is not an entry"),
        }
    };
    for range in &model.groups {
        let group: &'static str = format!("context_menu_group_{}", range.start).leak();
        assert!(
            crate::test_support::painted_control_quads(cx, group)
                .iter()
                .any(|(fill, _)| *fill == theme.colors.surface.panel.into()),
            "{group} is not on the header surface"
        );
    }
    let block = cx
        .debug_bounds(format!("context_menu_group_{}", open.start).leak())
        .unwrap();
    let header = cx.debug_bounds(selector(open.start)).unwrap();
    let last = (open.clone())
        .rev()
        .find(|ix| matches!(model.items[*ix], ContextMenuItem::Entry { .. }))
        .unwrap();
    let last = cx.debug_bounds(selector(last)).unwrap();
    assert_eq!(block.top(), header.top());
    assert_eq!(block.bottom(), last.bottom());
    // The commit's own actions stay on the plain menu surface below.
    let commit_action = (open.end..model.items.len())
        .rev()
        .find(|ix| {
            matches!(model.items[*ix], ContextMenuItem::Entry { .. })
                && !model.groups.iter().any(|range| range.contains(ix))
        })
        .unwrap();
    let commit_action = cx.debug_bounds(selector(commit_action)).unwrap();
    for range in &model.groups {
        let group = cx
            .debug_bounds(format!("context_menu_group_{}", range.start).leak())
            .unwrap();
        assert!(commit_action.top() >= group.bottom());
    }
}

#[gpui::test]
fn the_push_menu_disables_push_without_remotes_and_says_why(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let with_remote = ref_repo();
    let mut without_remotes = ref_repo();
    without_remotes.remotes = Loadable::Ready(Arc::new(Vec::new()));

    for (repo, expected_reason) in [
        (with_remote, None),
        (without_remotes, Some("Add a remote to push to first")),
    ] {
        let state = Arc::new(AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        });
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                this.state = state.clone();
                this.popover_host.update(cx, |host, cx| {
                    host.state = state;
                    let model = host
                        .context_menu_model(&PopoverKind::PushPicker, cx)
                        .expect("expected a push menu");
                    let (ix, disabled) = model
                        .items
                        .iter()
                        .enumerate()
                        .find_map(|(ix, item)| match item {
                            ContextMenuItem::Entry {
                                action,
                                disabled_reason,
                                ..
                            } if matches!(action.as_ref(), ContextMenuAction::Push { .. }) => {
                                Some((ix, disabled_reason.is_some()))
                            }
                            _ => None,
                        })
                        .expect("expected a Push entry");
                    assert_eq!(disabled, expected_reason.is_some());
                    assert_eq!(model.tooltip(ix).map(|text| text.as_ref()), expected_reason);
                });
            });
        });
    }
}

/// Force push is the one entry in this menu that rewrites published history, so
/// it sits last and behind a separator rather than among the ordinary pushes a
/// cursor is aimed at.
#[gpui::test]
fn the_push_menu_keeps_force_push_last_and_fenced_off(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let repo = ref_repo();
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    });

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.state = state.clone();
            this.popover_host.update(cx, |host, cx| {
                host.state = state;
                let model = host
                    .context_menu_model(&PopoverKind::PushPicker, cx)
                    .expect("expected a push menu");

                let force_push = model.items.last().expect("expected a trailing entry");
                assert!(
                    matches!(
                        force_push,
                        ContextMenuItem::Entry { label, action, .. }
                            if label.starts_with("Force push")
                                && matches!(
                                    action.as_ref(),
                                    ContextMenuAction::OpenPopover {
                                        kind: PopoverKind::ForcePushConfirm { .. }
                                    }
                                )
                    ),
                    "force push must be the last entry in the menu"
                );
                assert!(
                    matches!(
                        model.items[model.items.len() - 2],
                        ContextMenuItem::Separator
                    ),
                    "force push must be fenced off from the pushes above it"
                );
                // The ordinary pushes stay above the fence, in their own group.
                assert!(
                    model.items.iter().rev().skip(2).any(|item| matches!(
                        item,
                        ContextMenuItem::Entry { action, .. }
                            if matches!(action.as_ref(), ContextMenuAction::Push { .. })
                    )),
                    "the plain push action must stay above the separator"
                );
            });
        });
    });
}

#[gpui::test]
fn lfs_push_menu_preserves_the_structured_upstream_remote(cx: &mut gpui::TestAppContext) {
    use gitcomet_core::domain::Upstream;
    use gitcomet_core::large_files::{LargeFileCommand, LargeFileSupport};
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    // The first two upstreams have the same display label but target distinct remotes.
    for (remote, branch, expected) in [
        (Some("team/alice"), "main", "team/alice"),
        (Some("team"), "alice/main", "team"),
        (None, "", "origin"),
    ] {
        let mut repo = ref_repo();
        repo.branches = Loadable::Ready(Arc::new(vec![Branch {
            name: "main".into(),
            target: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
            upstream: remote.map(|remote| Upstream {
                remote: remote.into(),
                branch: branch.into(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }]));
        repo.remotes = Loadable::Ready(Arc::new(
            ["origin", "team", "team/alice"]
                .map(|name| Remote {
                    name: name.into(),
                    url: None,
                    default_branch: None,
                })
                .into(),
        ));
        let mut support = LargeFileSupport::default();
        support.lfs.has_local_store = true;
        repo.large_file_support = Loadable::Ready(Arc::new(support));
        let state = Arc::new(AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        });
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.state = state.clone();
                this.popover_host.update(cx, |host, cx| {
                    host.state = state;
                    let model = host
                        .context_menu_model(&PopoverKind::PushPicker, cx)
                        .unwrap();
                    let (label, remote) = model
                        .items
                        .iter()
                        .find_map(|item| match item {
                            ContextMenuItem::Entry { label, action, .. } => match action.as_ref() {
                                ContextMenuAction::RunLargeFileCommand {
                                    command: LargeFileCommand::LfsPushAll { remote },
                                    ..
                                } => Some((label, remote)),
                                _ => None,
                            },
                            _ => None,
                        })
                        .expect("LFS push entry");
                    assert_eq!(remote, expected);
                    assert!(
                        label.starts_with(&format!("Push all LFS objects to {expected}")),
                        "{label}"
                    );
                    let header = if expected == "origin" {
                        "Push"
                    } else {
                        "Push team/alice/main"
                    };
                    assert!(
                        matches!(&model.items[0], ContextMenuItem::Header(label) if label.as_ref() == header)
                    );
                });
            });
        });
    }
}

#[gpui::test]
fn tag_push_menu_keeps_actions_enabled_when_preview_is_unavailable_and_preserves_upstream_mode(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut repo = ref_repo();
    let request =
        super::super::tag_push::request(&repo, TagPushMode::All, &Default::default()).unwrap();
    repo.tag_push_previews[1] = Some(gitcomet_state::model::TagPushPreviewState {
        request,
        generation: 1,
        cancellation: gitcomet_core::services::CancellationToken::new(),
        result: Loadable::Error("authentication required".into()),
    });
    let state = Arc::new(AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    });
    cx.update(|window, app| view.update(app, |this, cx| {
        this.state = state.clone();
        this.popover_host.update(cx, |host, cx| {
            host.state = state;
            let model = host.context_menu_model(&PopoverKind::PushPicker, cx).unwrap();
            assert!(model.items.iter().any(|item| matches!(item, ContextMenuItem::Entry { label, disabled_reason: None, action, .. }
                if label.contains("Preview unavailable") && matches!(action.as_ref(), ContextMenuAction::PushWithTags { mode: TagPushMode::All, .. }))));
            host.context_menu_activate_action(ContextMenuAction::PushWithTags { repo_id: RepoId(1), mode: TagPushMode::All }, window, cx);
            assert_eq!(host.pending_tag_push.as_ref().unwrap().original.mode, TagPushMode::All);
            assert!(matches!(host.popover, Some(PopoverKind::PushSetUpstreamPrompt { .. })));
            host.close_popover(cx);
            assert!(host.pending_tag_push.is_none(), "tag mode must not stick to later pushes");
        });
    }));
}

#[test]
fn tag_push_on_adjusted_branch_can_set_upstream_when_annex_takeover_is_disabled() {
    let mut repo = ref_repo();
    let head = "adjusted/main(unlocked)";
    repo.head_branch = Loadable::Ready(head.into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: head.into(),
        target: CommitId("deadbeef".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let mut support = gitcomet_core::large_files::LargeFileSupport::default();
    support.annex.uuid = Some("u".into());
    repo.large_file_support = Loadable::Ready(Arc::new(support));
    let settings = gitcomet_state::model::LargeFileSettings {
        annex_pull_push: false,
        ..Default::default()
    };
    let request = super::super::tag_push::request(&repo, TagPushMode::All, &settings).unwrap();
    assert!(request.set_upstream);
    assert_eq!(request.local_branch, head);
    assert!(
        super::super::tag_push::request(&repo, TagPushMode::All, &Default::default()).is_none()
    );
}

#[gpui::test]
fn pull_controls_on_adjusted_branches_follow_annex_support_and_settings(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    let mut repo = ref_repo();
    let head = "adjusted/main(unlocked)";
    repo.head_branch = Loadable::Ready(head.into());
    repo.branches = Loadable::Ready(Arc::new(vec![Branch {
        name: head.into(),
        target: CommitId("deadbeef".into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }]));
    let mut annex = gitcomet_core::large_files::LargeFileSupport::default();
    annex.annex.uuid = Some("u".into());
    for support in [
        Loadable::Ready(Arc::new(annex)),
        Loadable::NotLoaded,
        Loadable::Loading,
        Loadable::Error("failed".into()),
        Loadable::Ready(Arc::default()),
    ] {
        repo.large_file_support = support;
        for takeover in [true, false] {
            let settings = gitcomet_state::model::LargeFileSettings {
                annex_pull_push: takeover,
                ..Default::default()
            };
            // An adjusted branch has no upstream, so only the annex takeover pulls.
            let enabled = takeover
                && match &repo.large_file_support {
                    Loadable::Ready(support) => support.annex.in_use(),
                    _ => true,
                };
            let pull_enabled =
                |repo: &RepoState| pull_unavailable_reason(repo, &settings).is_none();
            assert_eq!(pull_enabled(&repo), enabled, "main Pull button");
            let mut loading = repo.clone();
            loading.remotes = Loadable::Loading;
            loading.remote_branches = Loadable::Loading;
            assert_eq!(
                pull_enabled(&loading),
                enabled,
                "annex takeover does not need loaded remotes"
            );
            let state = Arc::new(AppState {
                active_repo: Some(repo.id),
                repos: vec![repo.clone()],
                large_file_settings: settings,
                ..AppState::test_default()
            });
            cx.update(|_, app| {
                view.update(app, |this, cx| {
                    this.popover_host.update(cx, |host, cx| {
                        host.state = state;
                        let model = host
                            .context_menu_model(&PopoverKind::PullPicker, cx)
                            .unwrap();
                        let modes: Vec<_> = model
                            .items
                            .iter()
                            .filter_map(|item| match item {
                                ContextMenuItem::Entry {
                                    disabled_reason,
                                    action,
                                    ..
                                } if matches!(action.as_ref(), ContextMenuAction::Pull { .. }) => {
                                    Some(disabled_reason.is_none())
                                }
                                _ => None,
                            })
                            .collect();
                        assert_eq!(modes, vec![enabled; 4]);
                    });
                });
            });
        }
    }
}

#[gpui::test]
fn tag_confirmation_refuses_a_branch_switch_even_at_the_same_commit(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let repo = ref_repo();
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.state = store.snapshot();
            host.context_menu_activate_action(
                ContextMenuAction::PushWithTags {
                    repo_id: RepoId(1),
                    mode: TagPushMode::All,
                },
                window,
                cx,
            );
            assert!(host.push_set_upstream_disabled_reason(cx).is_none());
            assert_eq!(
                host.tag_push_requests(cx).unwrap().1[0].local_branch,
                "main"
            );
            state.repos[0].head_branch = Loadable::Ready("release".into());
            store.replace_snapshot_for_test(Arc::new(state.clone()));
            // The UI can still show the old branch for a frame.
            host.submit_push_set_upstream(cx);
            assert!(host.pending_tag_push.is_some());
            host.state = store.snapshot();
            assert!(host.tag_push_requests(cx).is_none());
            assert_eq!(
                host.push_set_upstream_disabled_reason(cx),
                Some(super::super::tag_push::CHANGED)
            );
            host.submit_push_set_upstream(cx);
            assert!(matches!(
                host.popover,
                Some(PopoverKind::PushSetUpstreamPrompt { .. })
            ));

            // The original branch and tip must both match a live opening.
            state.repos[0].head_branch = Loadable::Ready("main".into());
            store.replace_snapshot_for_test(Arc::new(state));
            host.state = store.snapshot();
            assert!(host.push_set_upstream_disabled_reason(cx).is_none());
            host.submit_push_set_upstream(cx);
            assert!(host.pending_tag_push.is_none());
            assert!(host.popover.is_none());
        });
    });
}

#[gpui::test]
fn tag_confirmation_needs_explicit_reselection_if_its_remote_changes(
    cx: &mut gpui::TestAppContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut repo = ref_repo();
    let mirror = Remote {
        name: "private".into(),
        url: Some("ssh://example.test/team".into()),
        default_branch: None,
    };
    let origin = repo.remotes.ready().unwrap()[0].clone();
    repo.remotes = Loadable::Ready(Arc::new(vec![origin.clone(), mirror]));
    let mut state = AppState {
        active_repo: Some(repo.id),
        repos: vec![repo],
        ..AppState::test_default()
    };
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.state = store.snapshot();
            assert!(host.push_with_tags(RepoId(1), TagPushMode::All, None, window, cx));
            host.select_push_upstream_remote("private".into(), cx);
            assert_eq!(host.tag_push_requests(cx).unwrap().1[0].remote, "private");
            assert!(host.push_set_upstream_disabled_reason(cx).is_none());
            state.repos[0].remotes = Loadable::Ready(Arc::new(vec![origin.clone()]));
            store.replace_snapshot_for_test(Arc::new(state.clone()));
            host.submit_push_set_upstream(cx);
            assert!(host.pending_tag_push.is_some());
            host.state = store.snapshot();
            assert_eq!(host.selected_push_upstream_remote(), None);
            assert!(host.tag_push_requests(cx).is_none());
            assert!(host.push_set_upstream_disabled_reason(cx).is_some());
            host.submit_push_set_upstream(cx);
            assert!(host.pending_tag_push.is_some());
            super::super::push_set_upstream_prompt::toggle_remote_menu(host, cx);
            assert!(host.push_upstream_remote_menu_open);
            host.select_push_upstream_remote("origin".into(), cx);
            assert_eq!(host.tag_push_requests(cx).unwrap().1[0].remote, "origin");
            assert!(host.push_set_upstream_disabled_reason(cx).is_none());
            let pushed = gitcomet_core::tag_push::PushDestinations::from_urls(["/main", "/second"]);
            state.repos[0].push_destinations = Arc::new([("origin".into(), pushed)].into());
            store.replace_snapshot_for_test(Arc::new(state.clone()));
            host.submit_push_set_upstream(cx);
            assert!(
                host.pending_tag_push.is_some(),
                "push URLs changed even though the fetch URL stayed the same"
            );
            host.state = store.snapshot();
            assert!(host.tag_push_requests(cx).is_none());
            host.select_push_upstream_remote("origin".into(), cx);
            assert!(host.push_set_upstream_disabled_reason(cx).is_none());
            assert_eq!(
                host.tag_push_requests(cx).unwrap().1[0].expected_destinations,
                Some(pushed)
            );
            let changed = Remote {
                url: Some("ssh://example.test/other".into()),
                ..origin
            };
            state.repos[0].remotes = Loadable::Ready(Arc::new(vec![changed]));
            store.replace_snapshot_for_test(Arc::new(state));
            host.submit_push_set_upstream(cx);
            assert!(host.pending_tag_push.is_some());
            host.state = store.snapshot();
            assert!(host.push_set_upstream_disabled_reason(cx).is_some());
        });
    });
}

#[gpui::test]
fn push_picker_previews_do_not_follow_a_replaced_opening(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    let mut state = AppState {
        active_repo: Some(RepoId(1)),
        repos: vec![ref_repo()],
        ..AppState::test_default()
    };
    store.replace_snapshot_for_test(Arc::new(state.clone()));
    cx.update(|window, app| {
        let host = view.read(app).popover_host.clone();
        host.update(app, |host, cx| {
            host.state = store.snapshot();
            host.open_popover_centered(PopoverKind::PushPicker, window, cx);
            host.sync_tag_push_previews(cx);
            let old = host.tag_push_cancellations[0].clone();
            let requests = host.tag_push_requests(cx);
            state.repos[0] = ref_repo();
            store.replace_snapshot_for_test(Arc::new(state.clone()));
            host.state = store.snapshot();
            assert_eq!(host.tag_push_requests(cx), requests);
            host.sync_tag_push_previews(cx);
            assert!(old.is_cancelled());
            let replacement = host.tag_push_cancellations[0].clone();
            assert!(!replacement.is_cancelled());
            state.repos[0].open = Loadable::Loading;
            store.replace_snapshot_for_test(Arc::new(state));
            host.state = store.snapshot();
            host.sync_tag_push_previews(cx);
            assert!(replacement.is_cancelled());
            assert!(host.tag_push_cancellations.is_empty());
        });
    });
}

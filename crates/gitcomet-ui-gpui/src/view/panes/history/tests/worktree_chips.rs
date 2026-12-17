use super::*;
use crate::test_support::painted_control_quads as paint;
use crate::view::caches::history_worktree_chips_by_head;
use crate::view::test_support::{assert_active_badge, right_click_menu};
use gitcomet_core::domain::{Worktree, WorktreeDirtySummary};

fn worktree(path: impl Into<PathBuf>, head: Option<&str>, branch: Option<&str>) -> Worktree {
    Worktree {
        bare: false,
        path: path.into(),
        head: head.map(|head| CommitId(head.into())),
        branch: branch.map(str::to_owned),
        detached: false,
        last_activity: None,
        missing: false,
    }
}

#[test]
fn a_shared_tip_uses_the_worktrees_colour_only_above_the_commit() {
    let branches = vec![branch("main", "shared"), branch("topic", "shared")];
    let commits = [
        commit("newer", &["shared"], "newer"),
        commit("shared", &[], "shared"),
    ];
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: worktree_path("topic"),
        },
    );
    repo.branches = Loadable::Ready(Arc::new(branches.clone()));
    let colors = lane_colors::BranchLaneColors::for_repo(&repo);
    for head in ["topic", "HEAD"] {
        repo.head_branch = Loadable::Ready(head.into());
        repo.detached_head_commit = (head == "HEAD").then(|| commits[1].id.clone());
        let style = HistoryGraphStyle::for_repo(&repo, &colors);
        let graph = build_history_page_graph(
            LogScope::AllBranches,
            repo.detached_head_commit.as_ref(),
            Some(head),
            &branches,
            &[],
            &[],
            &commits,
            &style,
        );
        let above = graph.row_for_commit_ix(0).unwrap().lanes_now[0];
        assert!(above.reserved());
        assert_eq!(
            above.color_ix,
            colors.current_worktree(&repo).unwrap(),
            "{head}"
        );
        assert_eq!(
            graph.row_for_commit_ix(1).unwrap().node_color_ix,
            colors.branch("main")
        );
    }
}

#[test]
fn a_detached_worktree_keeps_its_colour_when_it_becomes_active() {
    let path = worktree_path("detached");
    let listed = Worktree {
        detached: true,
        ..worktree(&path, Some("parent"), None)
    };
    let summary = WorktreeDirtySummary {
        path: path.clone(),
        head: listed.head.clone(),
        detached: true,
        ..Default::default()
    };
    let mut repo = RepoState::new_opening(RepoId(1), RepoSpec { workdir: path });
    repo.head_branch = Loadable::Ready("HEAD".into());
    repo.history_state.history_scope = LogScope::AllBranches;
    repo.worktrees = Loadable::Ready(Arc::new(vec![
        worktree(worktree_path("main"), Some("tip"), Some("main")),
        listed,
    ]));
    let colors = lane_colors::BranchLaneColors::for_repo(&repo);
    let expected = Some(lane_colors::commit_color("parent"));
    let listed = repo.worktrees.ready().unwrap().get(1);
    assert_eq!(colors.listed_worktree(listed, None), expected);
    assert_eq!(colors.current_worktree(&repo), expected);
    assert_eq!(colors.linked_worktree(&summary), expected);
    assert_eq!(history_head(&repo), summary.head);
    repo.detached_head_commit = Some(CommitId("moved".into()));
    assert_eq!(
        colors.listed_worktree(listed, Some(&repo)),
        Some(lane_colors::commit_color("moved"))
    );
}

#[test]
fn eight_live_worktrees_get_distinct_slots_even_in_a_short_palette() {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: worktree_path("one"),
        },
    );
    let mut trees = ["one", "two", "three", "four", "five", "six"]
        .map(|name| worktree(worktree_path(name), Some(name), Some(name)))
        .to_vec();
    for (name, id) in [("seven", "main"), ("eight", "zz-23")] {
        trees.push(Worktree {
            detached: true,
            ..worktree(worktree_path(name), Some(id), None)
        });
    }
    // Neither an unavailable checkout nor a second copy of the same ref
    // should take a slot from an unrelated worktree.
    trees.push(Worktree {
        missing: true,
        ..worktree("missing", Some("lost"), Some("a"))
    });
    trees.push(Worktree {
        bare: true,
        ..worktree("bare", None, Some("b"))
    });
    trees.push(worktree("copy", Some("one"), Some("one")));
    repo.worktrees = Loadable::Ready(Arc::new(trees.clone()));
    let colors = lane_colors::BranchLaneColors::for_repo(&repo);
    let slot = |tree: &Worktree| colors.listed_worktree(Some(tree), None).unwrap();
    let mut seen = [false; 8];
    for tree in &trees[..8] {
        let short = usize::from(slot(tree)) % seen.len();
        assert!(!seen[short], "repeated palette slot for {tree:?}");
        seen[short] = true;
    }
    assert_eq!(slot(&trees[0]), slot(trees.last().unwrap()));
}

#[test]
fn other_worktrees_are_grouped_by_the_commit_they_have_checked_out() {
    let chips = history_worktree_chips_by_head(
        &[
            worktree("/wt/own", Some("c0"), Some("main")),
            worktree("/wt/bare", None, None),
            worktree("/wt/a", Some("c1"), Some("side")),
            worktree("/wt/b", Some("c1"), None),
        ],
        Path::new("/wt/own"),
    );

    assert!(
        !chips.contains_key(&CommitId("c0".into())),
        "this worktree's HEAD is the HEAD row, not a chip"
    );
    let on_c1: Vec<_> = chips[&CommitId("c1".into())]
        .iter()
        .map(|chip| (chip.path.clone(), chip.label.to_string()))
        .collect();
    assert_eq!(
        on_c1,
        vec![
            (PathBuf::from("/wt/a"), "side · a".to_string()),
            (PathBuf::from("/wt/b"), "b".to_string()),
        ]
    );
    assert_eq!(chips.len(), 1, "a worktree with no HEAD gets no chip");
}

struct Mounted<'a> {
    cx: &'a mut gpui::VisualTestContext,
    view: Entity<GitCometView>,
    history: Entity<HistoryView>,
    store: AppStore,
    tip_row: usize,
    base_row: usize,
}

fn worktree_path(folder: &str) -> PathBuf {
    // `/tmp/...` has no drive prefix on Windows, so opening it adds one.
    // Use absolute fixture paths that stay the same when opened.
    std::env::temp_dir()
        .join("history-worktree-chips")
        .join(folder)
}

/// `tip` on `base`, opened at `main` on `tip`; `others` are
/// `(folder, branch)` worktrees on `base`, and `dirty` the folders with changes.
fn mount<'a>(
    cx: &'a mut gpui::TestAppContext,
    others: &[(&str, &str)],
    dirty: &[&str],
) -> Mounted<'a> {
    let (store, events) = AppStore::new_test(Arc::new(BlockingBackend));
    let store_for_assert = store.clone();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));

    let repo_id = RepoId(1);
    let page = Arc::new(log_page(
        vec![commit("tip", &["base"], "tip"), commit("base", &[], "base")],
        None,
    ));
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: worktree_path("main"),
        },
    );
    repo.history_state.history_scope = LogScope::AllBranches;
    repo.head_branch = Loadable::Ready("main".to_string());
    repo.head_branch_rev = 1;
    let mut branches = vec![branch("main", "tip")];
    branches.extend(others.iter().map(|(_, name)| branch(name, "base")));
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.branches_rev = 1;
    repo.history_state.log = Loadable::Ready(Arc::clone(&page));
    repo.history_state.log_rev = 1;
    repo.history_state.log = Loadable::Ready(page);
    repo.history_state.log_rev = 1;
    let mut worktrees = vec![worktree(worktree_path("main"), Some("tip"), Some("main"))];
    worktrees.extend(
        others
            .iter()
            .map(|(folder, branch)| worktree(worktree_path(folder), Some("base"), Some(branch))),
    );
    repo.worktrees = Loadable::Ready(Arc::new(worktrees));
    repo.worktrees_rev = 1;
    repo.worktree_dirty = Loadable::Ready(Arc::new(
        dirty
            .iter()
            .map(|folder| WorktreeDirtySummary {
                path: worktree_path(folder),
                head: Some(CommitId("base".into())),
                branch: others
                    .iter()
                    .find(|(other, _)| other == folder)
                    .map(|(_, branch)| (*branch).to_owned()),
                modified: 1,
                ..Default::default()
            })
            .collect(),
    ));
    repo.worktree_dirty_rev = 1;
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(repo_id),
        ..AppState::test_default()
    });

    ensure_history_cache_for_tests(cx, &view, state);
    let history = cx.update(|_, app| view.read(app).main_pane.read(app).history_view.clone());
    wait_until(cx, "history rows", |cx| {
        cx.update(|_, app| {
            history
                .read(app)
                .history_cache
                .as_ref()
                .is_some_and(|cache| cache.base.row_vms.len() == 2)
        })
    });
    let (tip_row, base_row) = cx.update(|_, app| {
        history.update(app, |history, _| {
            let plan = history.ensure_history_list_plan();
            (plan.list_ix_for_visible(0), plan.list_ix_for_visible(1))
        })
    });
    for _ in 0..2 {
        crate::view::test_support::redraw(cx);
    }
    Mounted {
        cx,
        view,
        history,
        store: store_for_assert,
        tip_row,
        base_row,
    }
}

fn bounds_of(cx: &mut gpui::VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

fn wait_for_open(cx: &mut gpui::VisualTestContext, store: &AppStore, folder: &str) {
    let path = worktree_path(folder);
    wait_until(cx, &format!("{folder} to open"), |_| {
        store
            .snapshot()
            .repos
            .iter()
            .any(|repo| repo.spec.workdir == path)
    });
}

#[gpui::test]
fn clean_and_dirty_worktrees_sharing_a_commit_keep_their_own_branch_colours(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::lane_colors::{BranchLaneColorsCache, LaneChipColors, LaneTone, lane_rgba};

    let Mounted {
        cx,
        history,
        base_row,
        ..
    } = mount(cx, &[("clean", "side"), ("dirty", "fix")], &["dirty"]);
    let (theme, colours, selected) = cx.update(|_, app| {
        history.update(app, |view, cx| {
            let colours = BranchLaneColorsCache::default().get(view.active_repo().unwrap());
            (
                AppTheme::current(cx),
                colours,
                view.history_lane_highlight().lane(),
            )
        })
    });
    assert_ne!(colours.local("side"), colours.local("fix"));
    for (name, selector) in [
        ("side", format!("history_worktree_chip_{base_row}")),
        ("fix", format!("history_worktree_badge_{}", base_row - 1)),
    ] {
        let colour = colours.local(name).unwrap();
        let tone = LaneTone::beside(colour, selected.as_ref().map(|lane| lane.color_ix).into());
        let expected = LaneChipColors::new(theme, lane_rgba(theme, colour, tone));
        let quads = paint(cx, Box::leak(selector.into_boxed_str()));
        assert!(
            quads
                .iter()
                .any(|(_, border)| *border == expected.border.into()),
            "{name}"
        );
    }
}

#[gpui::test]
fn sidebar_worktree_badge_follows_the_log_even_when_its_branch_is_selected_at_a_shared_tip(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::branch_sidebar::BranchSidebarRow;
    use lane_colors::{BranchLaneColors, LaneChipColors, LaneTone, lane_rgba};

    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("one", "fix"), ("two", "side")], &[]);
    let mut state = cx.update(|_, app| history.read(app).state.clone());
    let repo = &mut Arc::make_mut(&mut state).repos[0];
    repo.history_state.selected_commit = Some(CommitId("base".into()));
    repo.history_state.selected_commit_rev += 1;
    let repo_id = repo.id;
    let color = BranchLaneColors::for_repo(repo).branch("side");
    ensure_history_cache_for_tests(cx, &view, state);
    let (theme, ix) = cx.update(|_, app| {
        let sidebar = view.read(app).sidebar_pane.clone();
        let ix = sidebar.update(app, |pane, cx| {
            pane.set_selected_branch(repo_id, BranchMenuTarget::local("side"), None, cx);
            let list = pane.branch_sidebar_presentation_cached().unwrap();
            let side = |row: &BranchSidebarRow| {
                matches!(row, BranchSidebarRow::Branch { name, .. } if name == "side")
            };
            list.rows.iter().position(side).expect("the selected branch")
        });
        (AppTheme::current(app), ix)
    });
    let badge: &'static str = format!("branch_worktree_badge_{ix}").leak();
    for (highlight, tone) in [(true, LaneTone::Washed), (false, LaneTone::Full)] {
        cx.update(|_, app| {
            history.update(app, |history, cx| {
                history.history_highlight_commit_chain = highlight;
                history.publish_lane_focus(cx);
            })
        });
        crate::view::test_support::redraw(cx);
        let border = LaneChipColors::new(theme, lane_rgba(theme, color, tone)).border;
        let quads = paint(cx, badge);
        assert!(
            quads.iter().any(|(_, edge)| *edge == border.into()),
            "{tone:?}: {quads:?}"
        );
    }
}

#[gpui::test]
fn selecting_a_branch_or_its_clean_worktree_uses_the_shared_commit_node_for_the_branch_icon(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("one", "fix"), ("two", "side")], &[]);
    let mut repo = cx.update(|_, app| history.read(app).active_repo().unwrap().clone());
    let tip = CommitId("base".into());
    repo.history_state.selected_commit = Some(tip.clone());
    let repo_id = repo.id;
    let colors = lane_colors::BranchLaneColors::for_repo(&repo);
    ensure_history_cache_for_tests(
        cx,
        &view,
        Arc::new(AppState {
            active_repo: Some(repo_id),
            repos: vec![repo],
            ..AppState::test_default()
        }),
    );
    for (from_worktree, highlight) in [(true, true), (true, false), (false, true), (false, false)] {
        let node = cx.update(|_, app| {
            history.update(app, |view, cx| {
                view.history_highlight_commit_chain = highlight;
                if from_worktree {
                    assert!(view.selected_branch.is_none());
                } else {
                    view.set_selected_branch(repo_id, BranchMenuTarget::local("side"), cx);
                }
                view.publish_lane_focus(cx);
                let base = &view.history_cache.as_ref().unwrap().base;
                base.graph_rows[base.visible_ix_by_commit[&tip]].node_color_ix
            })
        });
        assert_ne!(
            node,
            colors.branch("side"),
            "the two branches have distinct colours"
        );
        let (theme, selection) = cx.update(|_, app| {
            (
                AppTheme::current(app),
                published_selection(&history, repo_id, app),
            )
        });
        assert_eq!(
            selection.branch_icon_color(theme, &colors, "side", Some(&tip)),
            history_graph::lane_color(theme, node),
            "chain highlighting {highlight}, selected via worktree {from_worktree}"
        );
        // A pending-changes row or a click at a different tip must not
        // inherit the previous commit's node.
        for other in [None, Some(&CommitId("next".into()))] {
            assert_eq!(
                selection.branch_icon_color(theme, &colors, "side", other),
                history_graph::lane_color(theme, colors.branch("side"))
            );
        }
    }
}

fn published_selection(
    history: &Entity<HistoryView>,
    repo_id: RepoId,
    app: &App,
) -> lane_colors::LaneSelection {
    history.read(app).selected_lanes.read(app).for_repo(repo_id)
}

#[gpui::test]
fn separate_windows_with_the_same_repo_id_keep_their_own_graph_selection(
    cx: &mut gpui::TestAppContext,
) {
    let first = mount(cx, &[], &[]).history;
    let second = mount(cx, &[], &[]).history;
    let repo = RepoId(1);
    cx.update(|app| {
        first.update(app, |view, cx| {
            view.history_highlight_commit_chain = true;
            view.publish_lane_focus(cx);
        })
    });
    let selected = cx.update(|app| published_selection(&first, repo, app));
    assert!(matches!(selected.focus, lane_colors::LaneFocus::Lane(_)));
    cx.update(|app| {
        second.update(app, |view, cx| {
            view.history_highlight_commit_chain = false;
            view.publish_lane_focus(cx);
        })
    });
    cx.update(|app| {
        assert_eq!(published_selection(&first, repo, app), selected);
        assert_eq!(
            published_selection(&second, repo, app).focus,
            lane_colors::LaneFocus::Nothing
        );
    });
}

#[gpui::test]
fn opening_a_clean_worktree_uses_the_graph_node_for_the_checked_out_branch_icon(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("one", "fix"), ("two", "side")], &[]);
    let mut repo = cx.update(|_, app| history.read(app).active_repo().unwrap().clone());
    let tip = CommitId("base".into());
    repo.spec.workdir = worktree_path("two");
    repo.head_branch = Loadable::Ready("side".to_owned());
    repo.head_branch_rev += 1;
    repo.status = Loadable::Ready(Arc::new(Default::default()));
    let repo_id = repo.id;
    let colors = lane_colors::BranchLaneColors::for_repo(&repo);
    assert_eq!(
        history_primary_selection(&repo),
        Some(HistoryPrimarySelection::Commit(tip.clone()))
    );
    ensure_history_cache_for_tests(
        cx,
        &view,
        Arc::new(AppState {
            active_repo: Some(repo_id),
            repos: vec![repo],
            ..AppState::test_default()
        }),
    );
    let node = cx.update(|_, app| {
        let view = history.read(app);
        let base = &view.history_cache.as_ref().unwrap().base;
        base.graph_rows[base.visible_ix_by_commit[&tip]].node_color_ix
    });
    assert_ne!(node, colors.branch("side"));
    cx.update(|_, app| {
        let theme = AppTheme::current(app);
        let selection = published_selection(&history, repo_id, app);
        assert_eq!(
            selection.branch_icon_color(theme, &colors, "side", Some(&tip)),
            history_graph::lane_color(theme, node)
        );
    });
}

#[gpui::test]
fn published_sidebar_icons_use_the_commit_lane_for_refs_below_a_branch_tip(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted { cx, history, .. } = mount(cx, &[], &[]);
    let id = CommitId("base".into());
    for highlight in [true, false] {
        cx.update(|_, app| {
            history.update(app, |view, cx| {
                view.history_highlight_commit_chain = highlight;
                view.publish_lane_focus(cx);
            })
        });
        cx.update(|_, app| {
            let theme = AppTheme::current(app);
            let base = &history.read(app).history_cache.as_ref().unwrap().base;
            let node = &base.graph_rows[base.visible_ix_by_commit[&id]];
            assert_ne!(node.node_color_ix, lane_colors::commit_color(id.as_ref()));
            let colors = published_selection(&history, RepoId(1), app).commits;
            assert_eq!(
                colors.commit_color(theme, &id),
                Some(history_graph::lane_color(theme, node.node_color_ix))
            );
        });
    }
}

#[gpui::test]
fn dirty_worktrees_keep_the_displayed_palette_until_the_graph_is_replaced(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("dirty", "fix")], &["dirty"]);
    let mut next = cx.update(|_, app| history.read(app).state.clone());
    let repo = &mut Arc::make_mut(&mut next).repos[0];
    repo.history_state.worktree_selection = Some(worktree_path("dirty"));
    let original = repo.clone();
    let old = lane_colors::BranchLaneColors::for_repo(repo).branch("fix");
    let Loadable::Ready(trees) = &mut repo.worktrees else {
        unreachable!()
    };
    Arc::make_mut(trees).push(worktree(
        worktree_path("new"),
        Some("tip"),
        Some("aardvark"),
    ));
    repo.worktrees_rev += 1;
    let new = lane_colors::BranchLaneColors::for_repo(repo).branch("fix");
    assert_ne!(old, new);
    let inspect = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, app| {
            history.update(app, |view, _| {
                let selected = view.history_lane_highlight().lane().unwrap().color_ix;
                let tip = view.history_cache.as_ref().unwrap().base.graph_rows[1].node_color_ix;
                (selected, tip)
            })
        })
    };
    cx.update(|_, app| history.update(app, |view, _| view.state = next.clone()));
    assert_eq!(inspect(cx), (old, old));
    ensure_history_cache_for_tests(cx, &view, next.clone());
    assert_eq!(inspect(cx), (new, new));
    let rev = next.repos[0].worktrees_rev;
    let repo = &mut Arc::make_mut(&mut next).repos[0];
    repo.worktrees = original.worktrees;
    repo.worktrees_rev = rev + 1;
    cx.update(|_, app| history.update(app, |view, _| view.state = next.clone()));
    assert_eq!(inspect(cx), (new, new));
    ensure_history_cache_for_tests(cx, &view, next);
    assert_eq!(inspect(cx), (old, old));
}

#[gpui::test]
fn a_shared_tip_changes_its_icon_colour_only_when_the_new_graph_is_displayed(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("one", "fix"), ("two", "side")], &[]);
    let tip = CommitId("base".into());
    let mut next = cx.update(|_, app| history.read(app).state.clone());
    let repo = &mut Arc::make_mut(&mut next).repos[0];
    let id = repo.id;
    let colors = lane_colors::BranchLaneColors::for_repo(repo);
    repo.history_state.selected_commit = Some(tip.clone());
    let Loadable::Ready(branches) = &mut repo.branches else {
        unreachable!()
    };
    Arc::make_mut(branches)
        .iter_mut()
        .find(|branch| branch.name == "fix")
        .unwrap()
        .target = CommitId("tip".into());
    repo.branches_rev += 1;
    cx.update(|_, app| {
        history.update(app, |view, cx| {
            view.history_highlight_commit_chain = false;
            view.state = next.clone();
            view.publish_lane_focus(cx);
        })
    });
    let assert_displayed = |cx: &mut gpui::VisualTestContext, owner: &str| {
        cx.update(|_, app| {
            let base = &history.read(app).history_cache.as_ref().unwrap().base;
            let node = base.graph_rows[base.visible_ix_by_commit[&tip]].node_color_ix;
            assert_eq!(node, colors.branch(owner));
            let selection = published_selection(&history, id, app);
            let theme = AppTheme::current(app);
            assert_eq!(
                selection.branch_icon_color(theme, &colors, "side", Some(&tip)),
                history_graph::lane_color(theme, node),
            );
        })
    };
    assert_displayed(cx, "fix");
    ensure_history_cache_for_tests(cx, &view, next);
    assert_displayed(cx, "side");
}

#[gpui::test]
fn selecting_a_worktree_highlights_its_branch_even_if_another_owns_the_commit(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("clean", "fix"), ("dirty", "side")], &["dirty"]);
    let mut repo = cx.update(|_, app| history.read(app).active_repo().unwrap().clone());
    repo.history_state.worktree_selection = Some(worktree_path("dirty"));
    let repo_id = repo.id;
    let colours = lane_colors::BranchLaneColors::for_repo(&repo);
    ensure_history_cache_for_tests(
        cx,
        &view,
        Arc::new(AppState {
            active_repo: Some(repo.id),
            repos: vec![repo],
            ..AppState::test_default()
        }),
    );
    cx.update(|_, app| {
        history.update(app, |view, cx| {
            let selected = view.history_lane_highlight().lane().unwrap();
            let rows = &view.history_cache.as_ref().unwrap().base.graph_rows;
            assert_eq!(Some(rows[1].node_color_ix), colours.local("fix"));
            assert_eq!(Some(selected.color_ix), colours.local("side"));
            assert_eq!(
                selected.primary_at(1, rows[1].node_col),
                Some(selected.color_ix)
            );
            view.publish_lane_focus(cx);
        })
    });
    cx.update(|_, app| {
        let selection = published_selection(&history, repo_id, app);
        assert_eq!(selection.worktree, Some(lane_colors::LaneTone::Washed));
        let theme = AppTheme::current(app);
        let main = colours.branch("main");
        assert_eq!(
            selection.worktree_color(theme, main),
            lane_colors::lane_rgba(theme, main, lane_colors::LaneTone::Washed)
        );
    });
}

#[gpui::test]
fn worktrees_on_parallel_lanes_with_the_same_colour_fade_independently(
    cx: &mut gpui::TestAppContext,
) {
    use lane_colors::LaneTone;

    let Mounted {
        cx, history, view, ..
    } = mount(cx, &[("side", "zz-23")], &[]);
    let mut repo = cx.update(|_, app| history.read(app).active_repo().unwrap().clone());
    // zz-23 hashes to the same slot as main. Only other checked-out branches
    // can now exhaust the palette before this worktree chooses.
    let mut branches = repo.branches.ready().unwrap().as_ref().clone();
    let mut trees = repo.worktrees.ready().unwrap().as_ref().clone();
    for ix in 1..crate::theme::GRAPH_LANE_PALETTE_SIZE {
        let name = format!("z{ix}");
        branches.push(branch(&name, &name));
        trees.push(worktree(worktree_path(&name), Some(&name), Some(&name)));
    }
    repo.worktrees = Loadable::Ready(Arc::new(trees));
    repo.worktrees_rev += 1;
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.branches_rev += 1;
    repo.history_state.log = Loadable::Ready(Arc::new(log_page(
        vec![
            commit("tip", &["root"], "main"),
            commit("base", &["root"], "side"),
            commit("root", &[], "root"),
        ],
        None,
    )));
    repo.history_state.log_rev += 1;
    let colours = lane_colors::BranchLaneColors::for_repo(&repo);
    assert_eq!(colours.local("main"), colours.local("zz-23"));
    for (id, current, washed) in [
        ("tip", LaneTone::Full, vec![worktree_path("side")]),
        ("base", LaneTone::Washed, vec![]),
    ] {
        repo.history_state.selected_commit = Some(CommitId(id.into()));
        ensure_history_cache_for_tests(
            cx,
            &view,
            Arc::new(AppState {
                active_repo: Some(repo.id),
                repos: vec![repo.clone()],
                ..AppState::test_default()
            }),
        );
        cx.update(|_, app| history.update(app, |view, cx| view.publish_lane_focus(cx)));
        let selection = cx.update(|_, app| published_selection(&history, repo.id, app));
        assert_eq!(selection.worktree, Some(current), "{id}");
        assert_eq!(selection.washed_worktrees, washed, "{id}");
    }
}

/// A clean worktree has no row of its own, so its chip sits on the commit it
/// has checked out. A dirty one keeps its chip on its changes row.
#[gpui::test]
fn a_clean_worktree_gets_a_chip_on_its_head_commit(cx: &mut gpui::TestAppContext) {
    let Mounted {
        cx,
        view,
        history,
        store,
        tip_row,
        base_row,
    } = mount(cx, &[("clean", "side"), ("dirty", "fix")], &["dirty"]);

    let row = bounds_of(cx, format!("history_row_{base_row}")).expect("the base commit's row");
    let chip = bounds_of(cx, format!("history_worktree_chip_{base_row}"))
        .expect("the clean worktree should have a chip on the commit it has checked out");
    assert!(
        row.contains(&chip.center()) && chip.center().x > row.center().x,
        "the chip belongs at the end of its commit's message, got {chip:?} in {row:?}"
    );
    assert!(
        bounds_of(cx, format!("history_worktree_more_{base_row}")).is_none(),
        "the dirty worktree's chip is on its changes row, so nothing is folded here"
    );
    assert!(
        bounds_of(cx, format!("history_worktree_chip_{tip_row}")).is_none(),
        "this worktree gets no chip"
    );

    // The message ends where the chip starts, so pointing at the chip is not
    // pointing at the message.
    let hover_card_at = |position: Point<Pixels>, cx: &mut gpui::VisualTestContext| {
        cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(800));
        crate::view::test_support::redraw(cx);
        let shown = cx.debug_bounds("commit_message_hover").is_some();
        cx.update(|_, app| view.update(app, |view, cx| view.dismiss_commit_message_hover(cx)));
        shown
    };
    assert!(
        !hover_card_at(chip.center(), cx),
        "the commit message card must not open over the chip"
    );
    assert!(
        hover_card_at(point(chip.left() - px(40.0), chip.center().y), cx),
        "the message beside the chip still opens its card"
    );

    cx.simulate_click(chip.center(), gpui::Modifiers::default());
    assert!(
        cx.update(|_, app| history.read(app).pending_history_selections.is_empty()),
        "clicking the chip must not also select the commit under it"
    );
    wait_for_open(cx, &store, "clean");

    // Control: the same row, clicked beside the chip, selects its commit.
    cx.simulate_click(
        point(chip.left() - px(40.0), chip.center().y),
        gpui::Modifiers::default(),
    );
    assert!(
        cx.update(|_, app| !history.read(app).pending_history_selections.is_empty()),
        "a click on the row itself should select the commit"
    );
}

/// A commit shows one chip and "+N"; the "+N" opens a menu of every clean
/// worktree there, so the folded ones stay reachable. The chips take at most
/// half the message cell.
#[gpui::test]
fn more_worktrees_on_a_commit_fold_into_a_menu(cx: &mut gpui::TestAppContext) {
    let Mounted {
        cx,
        view,
        store,
        base_row,
        ..
    } = mount(
        cx,
        &[
            ("a-clean-worktree-with-a-long-folder-name", "first"),
            ("another-clean-worktree-with-a-long-name", "second"),
            ("dirty", "fix"),
        ],
        &["dirty"],
    );
    cx.simulate_resize(gpui::size(px(1100.0), px(700.0)));
    crate::view::test_support::redraw(cx);

    let message = cx.debug_bounds("history_message_header_cell").unwrap();
    let more_selector: &'static str = format!("history_worktree_more_{base_row}").leak();
    let first_selector: &'static str = format!("history_worktree_chip_{base_row}").leak();
    let chip = cx
        .debug_bounds(first_selector)
        .expect("the first worktree's chip");
    let more = cx
        .debug_bounds(more_selector)
        .expect("the rest fold into a +N chip");
    assert!(
        chip.right() <= more.left() && more.right() <= message.right(),
        "+N follows the chip at the end of the message cell"
    );
    assert!(
        chip.left() >= message.center().x - px(8.0),
        "the chips take at most half the message cell: {chip:?} in {message:?}"
    );

    let first = paint(cx, first_selector);
    cx.simulate_click(more.center(), gpui::Modifiers::default());
    cx.simulate_mouse_move(message.center(), None, gpui::Modifiers::default());
    crate::view::test_support::redraw(cx);
    assert_active_badge(cx, more_selector);
    assert_eq!(paint(cx, first_selector), first);
    assert_eq!(
        cx.update(|_, app| crate::view::test_support::popover_kind(view.read(app), app)),
        Some(PopoverKind::worktree(
            RepoId(1),
            WorktreePopoverKind::CommitMenu {
                commit_id: CommitId("base".into()),
            },
        ))
    );
    assert!(cx.debug_bounds("history_worktree_menu_0").is_some());
    assert!(
        cx.debug_bounds("history_worktree_menu_2").is_none(),
        "the dirty worktree is not on this row, so not in its menu"
    );
    let second = cx
        .debug_bounds("history_worktree_menu_1")
        .expect("the folded worktree is in the menu");
    cx.simulate_click(second.center(), gpui::Modifiers::default());
    wait_for_open(cx, &store, "another-clean-worktree-with-a-long-name");
}

#[gpui::test]
fn right_clicking_worktree_overflow_marks_the_badge_for_the_commit_menu(
    cx: &mut gpui::TestAppContext,
) {
    let Mounted {
        cx, view, base_row, ..
    } = mount(cx, &[("a", "first"), ("b", "second")], &[]);
    let selector: &'static str = format!("history_worktree_more_{base_row}").leak();
    assert_eq!(
        right_click_menu(cx, &view, selector),
        Some(PopoverKind::CommitMenu {
            repo_id: RepoId(1),
            commit_id: CommitId("base".into()),
            refs: CommitMenuRefs::All,
        })
    );
    assert_active_badge(cx, selector);
}

/// Right-clicking a worktree's chip opens the same menu as its sidebar row,
/// on a clean worktree's commit chip and on a dirty one's changes row alike.
#[gpui::test]
fn right_clicking_a_worktree_chip_opens_its_worktree_menu(cx: &mut gpui::TestAppContext) {
    let Mounted {
        cx,
        view,
        history,
        base_row,
        ..
    } = mount(cx, &[("clean", "side"), ("dirty", "fix")], &["dirty"]);
    let dirty_row = cx.update(|_, app| {
        history.update(app, |history, _| {
            history.ensure_history_list_plan().list_ix_for_worktree(0)
        })
    });
    let dirty_row = dirty_row.expect("the dirty worktree's changes row");
    cx.update(|_, app| crate::app::bind_text_input_keys_for_test(app));

    for (selector, folder, branch) in [
        (format!("history_worktree_chip_{base_row}"), "clean", "side"),
        (
            format!("history_worktree_badge_{dirty_row}"),
            "dirty",
            "fix",
        ),
    ] {
        let selector: &'static str = selector.leak();
        let resting = paint(cx, selector);
        assert_eq!(
            right_click_menu(cx, &view, selector),
            Some(PopoverKind::worktree(
                RepoId(1),
                WorktreePopoverKind::Menu {
                    path: worktree_path(folder),
                    branch: Some(branch.to_owned()),
                },
            )),
            "right-clicking {selector} should open {folder}'s worktree menu"
        );
        assert_active_badge(cx, selector);
        if folder == "clean" {
            cx.simulate_keystrokes("escape");
        } else {
            cx.simulate_click(point(px(2.0), px(2.0)), gpui::Modifiers::default());
        }
        crate::view::test_support::redraw(cx);
        assert!(cx.update(|_, app| !view.read(app).popover_host.read(app).is_open()));
        assert_eq!(paint(cx, selector), resting, "{selector} after dismissal");
    }
}

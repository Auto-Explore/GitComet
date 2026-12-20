use super::*;
use gitcomet_core::domain::CommitId;

fn branch(name: &str, target: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId(target.into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn remote(name: &str, target: &str) -> RemoteBranch {
    RemoteBranch {
        remote: "origin".into(),
        name: name.into(),
        target: CommitId(target.into()),
    }
}

#[test]
fn worktrees_agree_on_branch_colours_even_when_the_palette_overflows() {
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::Loadable;

    let mut branches: Vec<_> = (0..=GRAPH_LANE_PALETTE_SIZE)
        .map(|ix| branch(&format!("feature/{ix}"), "a"))
        .collect();
    let cache = BranchLaneColorsCache::default();
    let colours = |id, head: &str, branches: &[Branch]| {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: head.into(),
            },
        );
        repo.head_branch = Loadable::Ready(head.into());
        repo.branches = Loadable::Ready(Arc::new(branches.to_vec()));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![remote("feature/0", "b")]));
        cache.get(&repo)
    };
    let first = colours(1, "feature/0", &branches);
    branches.reverse();
    let second = colours(2, "feature/1", &branches);
    let detached = colours(3, "HEAD", &branches);
    assert_eq!(first, second);
    assert_eq!(first, detached);
    assert_eq!(first.local("feature/0"), second.remote("feature/0"));
}

#[test]
fn checked_out_branches_stay_distinguishable_when_other_branches_fill_the_palette() {
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::Loadable;

    let names = [
        "repository-settings",
        "feat/sidebar-one-line",
        "feat/git-flow",
        "selective-stash",
    ];
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: names[0].into(),
        },
    );
    let mut branches = names.map(|name| branch(name, name)).to_vec();
    branches.extend((0..288).map(|ix| branch(&format!("backup/{ix}"), "old")));
    repo.branches = Loadable::Ready(Arc::new(branches));
    repo.remote_branches = Loadable::Ready(Arc::new(vec![remote(names[0], "remote")]));
    let cache = BranchLaneColorsCache::default();
    let initial = cache.get(&repo);
    assert_eq!(initial.branch(names[0]), initial.branch(names[1]));
    let listed = names.map(|name| Worktree {
        path: name.into(),
        branch: Some(name.into()),
        head: Some(CommitId(name.into())),
        bare: false,
        detached: false,
        last_activity: None,
        missing: false,
        locked: None,
    });
    repo.worktrees = Loadable::Ready(Arc::new(listed.to_vec()));
    repo.worktrees_rev += 1;
    let colors = cache.get(&repo);
    let tips = crate::view::caches::HistoryGraphStyle::for_repo(&repo, &colors).tip_colors;
    let indices = names.map(|name| colors.branch(name));
    for (tree, index) in listed.iter().zip(indices) {
        let name = tree.branch.as_deref().unwrap();
        assert_eq!(colors.listed_worktree(Some(tree), None), Some(index));
        assert_eq!(colors.remote(name), Some(index));
        assert_eq!(tips.by_commit[name], index);
        repo.head_branch = Loadable::Ready(name.to_owned());
        assert_eq!(colors.current_worktree(&repo), Some(index));
    }
    for theme in [AppTheme::gitcomet_dark(), AppTheme::gitcomet_light()] {
        for tone in [LaneTone::Full, LaneTone::Washed] {
            let lanes = indices.map(|index| lane_rgba(theme, index, tone));
            for (ix, a) in lanes.iter().enumerate() {
                for b in &lanes[..ix] {
                    let delta = (a.red - b.red)
                        .abs()
                        .max((a.green - b.green).abs())
                        .max((a.blue - b.blue).abs());
                    let min = if tone == LaneTone::Full { 0.30 } else { 0.075 };
                    assert!(delta >= min, "{tone:?} {indices:?}: {a:?} and {b:?}");
                }
            }
        }
    }
    let mut reversed = listed.to_vec();
    reversed.reverse();
    repo.worktrees = Loadable::Ready(Arc::new(reversed));
    repo.worktrees_rev += 1;
    assert!(
        Arc::ptr_eq(&colors, &cache.get(&repo)),
        "reordering worktrees must not reassign the same colours"
    );
    let mut changed = listed.to_vec();
    changed[0].last_activity = Some(std::time::SystemTime::UNIX_EPOCH);
    repo.worktrees = Loadable::Ready(Arc::new(changed));
    repo.worktrees_rev += 1;
    assert!(
        Arc::ptr_eq(&colors, &cache.get(&repo)),
        "a status refresh must not reassign the same colours"
    );
}

#[test]
fn branches_keep_distinct_colours_while_the_palette_lasts() {
    let branches: Vec<_> = (0..GRAPH_LANE_PALETTE_SIZE)
        .map(|ix| branch(&format!("feature/{ix}"), "a"))
        .collect();
    let colors = BranchLaneColors::new(&branches, &[]);
    let mut seen: Vec<_> = branches
        .iter()
        .map(|branch| colors.local(&branch.name).unwrap())
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), branches.len());
    assert!(seen.contains(&0));
}

/// A branch's colour does not move when unrelated branches come and go, unless
/// one of them holds its hashed colour first.
#[test]
fn a_branch_colour_is_its_names_hash_not_its_position() {
    let alone = BranchLaneColors::new(&[branch("topic", "a")], &[]);
    let among = BranchLaneColors::new(
        &[branch("zzz-later", "b"), branch("topic", "a")],
        &[remote("elsewhere", "c")],
    );
    assert_eq!(alone.local("topic"), among.local("topic"));
}

#[test]
fn a_remote_branch_shares_its_local_branchs_colour() {
    let colors = BranchLaneColors::new(
        &[branch("topic", "a")],
        &[remote("topic", "b"), remote("remote-only", "c")],
    );
    assert_eq!(colors.remote("topic"), colors.local("topic"));
    assert!(colors.remote("remote-only").is_some());
    assert_ne!(colors.remote("remote-only"), colors.local("topic"));
}

#[test]
fn filtering_a_remote_keeps_the_visible_branch_in_its_sidebar_colour() {
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::Loadable;

    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: "repo".into(),
        },
    );
    let mut visible = remote("feature-19", "visible");
    visible.remote = "upstream".into();
    repo.remote_branches = Loadable::Ready(Arc::new(vec![remote("feature", "hidden"), visible]));
    crate::view::test_support::hide_remotes_in_history(&mut repo, &["origin"]);
    let colors = BranchLaneColors::for_repo(&repo);
    let style = crate::view::caches::HistoryGraphStyle::for_repo(&repo, &colors);
    assert_ne!(colors.remote("feature"), colors.remote("feature-19"));
    assert_eq!(
        style.tip_colors.by_commit["visible"],
        colors.remote("feature-19").unwrap()
    );
    assert!(!style.tip_colors.by_commit.contains_key("hidden"));
    assert!(style.remote_tips.contains(&CommitId("hidden".into())));
}

#[test]
fn indexed_and_hex_commit_ids_seed_the_same_colour() {
    for len in [20, 32] {
        let raw: Vec<u8> = (0..len).collect();
        let hex = gitcomet_core::hex::encode(&raw);
        assert_eq!(commit_color(&hex), preferred_color(&raw));
    }
}

#[test]
fn shared_tips_prefer_local_then_integration_then_name() {
    let branches = [
        branch("b-local", "x"),
        branch("main", "y"),
        branch("a-local", "y"),
    ];
    let remotes = [remote("a-remote", "x"), remote("zz", "z")];
    let colors = BranchLaneColors::new(&branches, &remotes);
    let tips = colors.tip_colors(&branches, &remotes);
    assert_eq!(tips.by_commit["x"], colors.local("b-local").unwrap());
    assert_eq!(tips.by_commit["y"], colors.local("main").unwrap());
    assert_eq!(tips.by_commit["z"], colors.remote("zz").unwrap());
}

#[test]
fn a_lane_washes_beside_another_selected_lane_or_an_unknown_one() {
    assert_eq!(LaneTone::beside(3, LaneFocus::Nothing), LaneTone::Full);
    assert_eq!(LaneTone::beside(3, LaneFocus::Lane(3)), LaneTone::Full);
    assert_eq!(LaneTone::beside(3, LaneFocus::Lane(4)), LaneTone::Washed);
    assert_eq!(LaneTone::beside(3, LaneFocus::Unknown), LaneTone::Washed);
    let theme = AppTheme::gitcomet_dark();
    assert_ne!(
        lane_rgba(theme, 3, LaneTone::Washed),
        lane_rgba(theme, 3, LaneTone::Full)
    );
}

fn commit(id: &str, parents: &[&str]) -> gitcomet_core::domain::Commit {
    gitcomet_core::domain::Commit {
        id: CommitId(id.into()),
        parent_ids: parents
            .iter()
            .map(|parent| CommitId((*parent).into()))
            .collect(),
        summary: id.into(),
        author: "a".into(),
        time: std::time::SystemTime::UNIX_EPOCH,
    }
}

#[test]
fn changing_worktrees_moves_the_left_column_without_recolouring_the_history() {
    let commits = [
        commit("feature", &["f"]),
        commit("main", &["m", "merged"]),
        commit("merged", &["base"]),
        commit("m", &["base"]),
        commit("f", &["base"]),
        commit("base", &["root"]),
        commit("root", &[]),
    ];
    let branches = [branch("main", "main"), branch("feature", "feature")];
    let tips = BranchLaneColors::new(&branches, &[]).tip_colors(&branches, &[]);
    let graph = |head| {
        crate::view::history_graph::compute_graph_lanes_styled(
            &commits,
            ["main", "feature"],
            Some(head),
            &[],
            &tips,
        )
        .0
    };
    let main = graph("main");
    let feature = graph("feature");
    assert_eq!(main[1].node_col, 0);
    assert_eq!(feature[0].node_col, 0);
    let main_colour = main[1].node_color_ix;
    let feature_colour = feature[0].node_color_ix;
    assert_ne!(main_colour, feature_colour);
    assert_eq!(main[0].lanes_now[0].color_ix, main_colour);
    for (ix, commit) in commits.iter().enumerate() {
        assert_eq!(
            main[ix].node_color_ix,
            feature[ix].node_color_ix,
            "commit {}",
            commit.id.as_ref()
        );
    }
    for rows in [main, feature] {
        let selected = crate::view::rows::history_graph_paint::selected_lane_at(
            &rows,
            &Default::default(),
            1,
            None,
        )
        .unwrap();
        let last = rows.len() - 1;
        assert_eq!(
            selected.primary_at(last, rows[last].node_col),
            Some(main_colour)
        );
    }
}

#[test]
fn reserving_a_later_head_does_not_change_an_unnamed_merge_lane_with_a_full_palette() {
    let commits = [
        commit("tip", &["first", "feature-19"]),
        commit("feature-19", &["base"]),
        commit("other", &["base"]),
        commit("first", &["base"]),
        commit("base", &[]),
    ];
    let mut branches = vec![branch("main", "tip"), branch("feature", "other")];
    for ix in branches.len()..GRAPH_LANE_PALETTE_SIZE {
        let name = format!("z{ix}");
        branches.push(branch(&name, &name));
    }
    let colors = BranchLaneColors::new(&branches, &[]);
    let tips = colors.tip_colors(&branches, &[]);
    assert_eq!(colors.local("feature"), Some(commit_color("feature-19")));
    let graph = |head| {
        crate::view::history_graph::compute_graph_lanes_styled(
            &commits,
            ["tip", "other"],
            Some(head),
            &[],
            &tips,
        )
        .0
    };
    let main = graph("tip");
    let other = graph("other");
    assert_eq!(main[1].node_color_ix, other[1].node_color_ix);
    for rows in [main, other] {
        let color = rows[1].node_color_ix;
        assert_eq!(rows[2].node_color_ix, color);
        assert_ne!(rows[1].node_col, rows[2].node_col);
        for (anchor, unrelated) in [(1, 2), (2, 1)] {
            let selected = crate::view::rows::history_graph_paint::selected_lane_at(
                &rows,
                &Default::default(),
                anchor,
                None,
            )
            .unwrap();
            assert_eq!(
                selected.primary_at(anchor, rows[anchor].node_col),
                Some(color)
            );
            assert_eq!(
                selected.primary_at(unrelated, rows[unrelated].node_col),
                None
            );
        }
    }
}

#[test]
fn a_detached_head_on_an_existing_lane_does_not_recolour_its_ancestors() {
    let commits = [
        commit("tip", &["first", "feature"]),
        commit("feature", &["topic"]),
        commit("topic", &["base"]),
        commit("first", &["base"]),
        commit("base", &[]),
    ];
    let branches = [branch("main", "tip")];
    let tips = BranchLaneColors::new(&branches, &[]).tip_colors(&branches, &[]);
    let graph = |head| {
        crate::view::history_graph::compute_graph_lanes_styled(
            &commits,
            ["tip"],
            Some(head),
            &[],
            &tips,
        )
        .0
    };
    let main = graph("tip");
    let detached = graph("topic");
    assert_eq!(main[2].node_color_ix, detached[2].node_color_ix);
    assert_eq!(main[4].node_color_ix, detached[4].node_color_ix);
}

#[test]
fn a_linear_log_uses_the_first_tips_colour_even_without_forks() {
    let branches = [branch("main", "tip")];
    let tips = BranchLaneColors::new(&branches, &[]).tip_colors(&branches, &[]);
    let commits = [commit("tip", &["parent"]), commit("parent", &[])];
    for page in [&commits[..1], &commits[..]] {
        let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
            page,
            [],
            Some("tip"),
            &[],
            &tips,
        );
        for row in rows {
            assert_eq!(row.node_color_ix, 42);
            assert!(
                row.lanes_now
                    .iter()
                    .chain(&row.lanes_next)
                    .all(|lane| lane.color_ix == 42)
            );
        }
    }
}

/// The log draws each branch's lane in the colour the sidebar gives its badges,
/// even where the walk would have picked another.
#[test]
fn the_graph_draws_each_branch_tip_in_its_assigned_colour() {
    // main: m2 - m1 - base; topic: t1 - base; other: o1 - base.
    let commits = [
        commit("m2", &["m1"]),
        commit("t1", &["base"]),
        commit("o1", &["base"]),
        commit("m1", &["base"]),
        commit("base", &[]),
    ];
    let branches = [
        branch("main", "m2"),
        branch("topic", "t1"),
        branch("other", "o1"),
    ];
    let colors = BranchLaneColors::new(&branches, &[]);
    let tips = colors.tip_colors(&branches, &[]);
    let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
        &commits,
        ["m2", "t1", "o1"],
        Some("m2"),
        &[],
        &tips,
    );
    assert_eq!(rows[0].node_color_ix, colors.local("main").unwrap());
    assert_eq!(rows[1].node_color_ix, colors.local("topic").unwrap());
    assert_eq!(rows[2].node_color_ix, colors.local("other").unwrap());
}

/// The owner's report: branches forked from `dev` arrive at its tip on
/// their own lanes, and the tip took the first one's colour, so the log drew
/// `dev` in a colour its badges elsewhere do not wear. From its tip on, the
/// lane is `dev`'s; above it each fork keeps its own.
#[test]
fn a_tip_where_lanes_converge_takes_its_branchs_colour() {
    // a: a1 - d; b: b1 - d; dev: d - base; main (checked out): h - base.
    let commits = [
        commit("a1", &["d"]),
        commit("b1", &["d"]),
        commit("d", &["base"]),
        commit("h", &["base"]),
        commit("base", &[]),
    ];
    let branches = [
        branch("a", "a1"),
        branch("b", "b1"),
        branch("dev", "d"),
        branch("main", "h"),
    ];
    let colors = BranchLaneColors::new(&branches, &[]);
    let tips = colors.tip_colors(&branches, &[]);
    let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
        &commits,
        ["a1", "b1", "d", "h"],
        Some("h"),
        &[],
        &tips,
    );
    let dev = colors.local("dev").unwrap();
    assert_eq!(rows[0].node_color_ix, colors.local("a").unwrap());
    assert_eq!(rows[1].node_color_ix, colors.local("b").unwrap());
    assert_eq!(rows[2].node_color_ix, dev, "dev's tip is dev's colour");
    let below = rows[2].lanes_next[usize::from(rows[2].node_col)];
    assert_eq!(
        (below.color_ix, below.starts_at_node()),
        (dev, true),
        "the lane leaving the tip is dev's, begun at its node"
    );
    let above = rows[2].lanes_now[usize::from(rows[2].node_col)];
    assert_eq!(
        above.color_ix,
        colors.local("a").unwrap(),
        "the lane arriving from the fork above keeps the fork's colour"
    );
    assert_eq!(rows[3].node_color_ix, colors.local("main").unwrap());
}

/// The same on the checked-out branch's lane: it is that branch's down to
/// the next branch tip it passes, `origin/main` here, and that branch's
/// from there on.
#[test]
fn the_main_lane_takes_the_colour_of_each_branch_tip_it_passes() {
    // feature (checked out): f2 - f1 - m; origin/main: m - base.
    let commits = [
        commit("f2", &["f1"]),
        commit("f1", &["m"]),
        commit("m", &["base"]),
        commit("base", &[]),
    ];
    let branches = [branch("feature", "f2")];
    let remotes = [remote("main", "m")];
    let colors = BranchLaneColors::new(&branches, &remotes);
    let tips = colors.tip_colors(&branches, &remotes);
    let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
        &commits,
        ["f2", "m"],
        Some("f2"),
        &[],
        &tips,
    );
    let main = colors.remote("main").unwrap();
    let feature = colors.local("feature").unwrap();
    assert_ne!(main, feature);
    assert_eq!(
        [0, 1, 2, 3].map(|row| rows[row].node_color_ix),
        [feature, feature, main, main]
    );
    assert_eq!(
        [0, 1, 2, 3].map(|row| rows[row].node_col),
        [rows[0].node_col; 4],
        "one lane throughout, with no fork beside it"
    );
    assert!(rows[2].joins_in.is_empty());
}

/// A current-branch view gives the graph no branch heads, so nothing forks,
/// but its one lane still changes colour at each branch tip it passes: the
/// tip's chip there matches the branch's badges too.
#[test]
fn a_current_branch_view_colours_its_lane_at_each_tip() {
    let commits = [
        commit("f2", &["f1"]),
        commit("f1", &["dev"]),
        commit("dev", &["m"]),
        commit("m", &[]),
    ];
    let branches = [branch("feature", "f2"), branch("dev", "dev")];
    let remotes = [remote("main", "m")];
    let colors = BranchLaneColors::new(&branches, &remotes);
    let tips = colors.tip_colors(&branches, &remotes);
    let (rows, _) = crate::view::history_graph::compute_graph_lanes_styled(
        &commits,
        [],
        Some("f2"),
        &[],
        &tips,
    );
    assert_eq!(
        [0, 1, 2, 3].map(|row| rows[row].node_color_ix),
        [
            colors.local("feature").unwrap(),
            colors.local("feature").unwrap(),
            colors.local("dev").unwrap(),
            colors.remote("main").unwrap(),
        ]
    );
    assert!(
        rows.iter()
            .all(|row| row.node_col == rows[0].node_col && row.joins_in.is_empty()),
        "one lane, nothing forked"
    );
}

/// Each repository keeps its own highlighted lane: another tab's log clearing
/// its selection leaves the active repository's badges faded.
#[test]
fn each_repository_keeps_its_own_selected_lane() {
    use gitcomet_state::model::RepoId;
    let mut selected = SelectedLaneColors::default();
    let mut first = LaneSelection {
        focus: LaneFocus::Lane(5),
        worktree: Some(LaneTone::Full),
        ..Default::default()
    };
    let pending = LaneSelection {
        focus: LaneFocus::Unknown,
        ..Default::default()
    };
    let idle = LaneSelection::default();
    assert!(selected.set(RepoId(1), first.clone()));
    assert!(!selected.set(RepoId(1), first.clone()));
    assert_eq!(selected.for_repo(RepoId(2)), idle);
    assert!(!selected.is_settled(RepoId(2)));
    assert!(selected.set(RepoId(2), pending));
    assert!(!selected.is_settled(RepoId(2)));
    assert!(selected.set(RepoId(2), idle.clone()));
    assert!(selected.is_settled(RepoId(2)) && selected.holds(RepoId(2), &idle));
    assert!(!selected.set(RepoId(2), idle.clone()));
    assert_eq!(selected.for_repo(RepoId(1)), first);
    first.worktree = Some(LaneTone::Washed);
    assert!(selected.set(RepoId(1), first.clone()));
    assert!(selected.set(RepoId(1), idle.clone()));
    assert!(selected.holds(RepoId(1), &idle));
}

#[test]
fn a_washed_lanes_label_greys_out() {
    let theme = AppTheme::gitcomet_dark();
    let full = theme.colors.foreground.emphasis;
    assert_eq!(label_rgba(theme, full, LaneTone::Full), full);
    assert_eq!(
        label_rgba(theme, full, LaneTone::Washed),
        theme.colors.foreground.secondary
    );
}

use super::*;
use gitcomet_core::history_index::HistoryIndexBuilder;
use gitcomet_core::services::HistorySnapshot;

fn raw(row: usize) -> [u8; 20] {
    let mut raw = [0u8; 20];
    raw[..8].copy_from_slice(&(row as u64 + 1).to_be_bytes());
    raw
}

fn branch(name: &str, target: CommitId) -> Branch {
    Branch {
        name: name.into(),
        target,
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

#[test]
fn a_merge_lane_and_a_branch_using_the_same_slot_stay_separate_across_windows() {
    let cancel = CancellationToken::new();
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot("overlapping-lanes".into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    let parents: &[&[usize]] = &[&[1, 2], &[5], &[5], &[4], &[6], &[], &[]];
    for (row, parents) in parents.iter().enumerate() {
        let ids = parents.iter().copied().map(raw).collect::<Vec<_>>();
        builder
            .push(&raw(row), ids.iter().map(|id| id.as_slice()), false)
            .unwrap();
    }
    let index = builder.finish(&cancel).unwrap();
    // Reserve the entire palette. The unnamed second parent can now draw
    // the same colour as a branch that starts further down the page.
    let mut branches = vec![
        branch("main", index.commit_id(0).unwrap()),
        branch("feature-18", index.commit_id(3).unwrap()),
    ];
    for ix in branches.len()..crate::theme::GRAPH_LANE_PALETTE_SIZE {
        let name = format!("z{ix}");
        branches.push(branch(&name, CommitId(name.clone().into())));
    }
    for head in &branches[..2] {
        let graph = IndexedGraph::build(
            index.clone(),
            &branches,
            &[],
            &[],
            Some(&head.name),
            Some(head.target.as_ref()),
            &cancel,
        )
        .unwrap();
        let window = graph.window(0..parents.len(), &cancel).unwrap();
        let rows = &window.rows;
        let color = rows[2].node_color_ix;
        assert_eq!(color, rows[3].node_color_ix);
        assert_ne!(rows[2].node_col, rows[3].node_col);
        for anchor in [2, 3, 6] {
            for start in [0, 2, 3, 4, 6] {
                let selection = graph
                    .selected_lane(anchor, None, start, &cancel)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    graph.tip_on_lane(&branches[1].target, &selection),
                    Some(anchor != 2),
                    "the sidebar badge follows the branch even when its tip is offscreen"
                );
                for (offset, row) in rows[start..].iter().enumerate() {
                    let highlighted = selection.on_row(offset, row);
                    let expected = if anchor == 2 {
                        start + offset == 2
                    } else {
                        matches!(start + offset, 3 | 4 | 6)
                    };
                    assert_eq!(
                        highlighted.node == Some(row.node_color_ix),
                        expected,
                        "head {} anchor {anchor} start {start} offset {offset}",
                        head.name
                    );
                }
            }
        }
    }
}

#[test]
fn switching_worktrees_preserves_colours_and_the_selected_lane_across_a_checkpoint() {
    let cancel = CancellationToken::new();
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot("worktrees".into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    let main = CHECKPOINT_STRIDE + 1;
    let root = main + 2;
    for row in 0..=root {
        let parent = (row < root).then(|| raw(if row == main - 1 { main + 1 } else { row + 1 }));
        builder
            .push(&raw(row), parent.iter().map(|id| id.as_slice()), false)
            .unwrap();
    }
    let index = builder.finish(&cancel).unwrap();
    let branches = [
        branch("feature", index.commit_id(0).unwrap()),
        branch("main", index.commit_id(main).unwrap()),
    ];
    let main_color = preferred_color(b"main");
    let feature_color = preferred_color(b"feature");
    let start = CHECKPOINT_STRIDE;
    for head in &branches {
        let graph = IndexedGraph::build(
            index.clone(),
            &branches,
            &[],
            &[],
            Some(&head.name),
            Some(head.target.as_ref()),
            &cancel,
        )
        .unwrap();
        let window = graph.window(start..root + 1, &cancel).unwrap();
        let colors = window
            .rows
            .iter()
            .map(|row| row.node_color_ix)
            .collect::<Vec<_>>();
        assert_eq!(colors, [feature_color, main_color, main_color, main_color]);
        let selected = graph
            .selected_lane(main, None, start, &cancel)
            .unwrap()
            .unwrap();
        assert!(
            selected
                .on_row(root - start, &window.rows[root - start])
                .node
                == Some(main_color),
            "{}",
            head.name
        );
    }
}

#[test]
fn branch_line_style_uses_remote_branch_presence_and_survives_checkpoints() {
    use gitcomet_core::domain::Upstream;
    let count = CHECKPOINT_STRIDE + 4;
    let cancellation = CancellationToken::new();
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot("line-style".into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    for row in 0..count {
        let parent = match row {
            0 => Some(2),
            1 => Some(CHECKPOINT_STRIDE + 1),
            row if row < count - 1 => Some(row + 1),
            _ => None,
        };
        let parent = parent.map(raw);
        builder
            .push(&raw(row), parent.iter().map(|id| id.as_slice()), false)
            .unwrap();
    }
    let index = builder.finish(&cancellation).unwrap();
    let id = |row| index.commit_id(row).unwrap();
    let upstream = |branch: &str| Upstream {
        remote: "origin".into(),
        branch: branch.into(),
    };
    let branches = [
        Branch {
            name: "local-main".into(),
            target: id(0),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
        Branch {
            name: "feature".into(),
            target: id(1),
            upstream: Some(upstream("feature")),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        },
    ];
    let remotes = [
        RemoteBranch {
            remote: "origin".into(),
            name: "main".into(),
            target: id(CHECKPOINT_STRIDE),
        },
        RemoteBranch {
            remote: "origin".into(),
            name: "feature".into(),
            target: id(CHECKPOINT_STRIDE + 1),
        },
    ];
    let head = id(0);
    let graph = IndexedGraph::build_styled_reusing(
        index,
        &branches,
        &remotes,
        &[],
        Some("local-main"),
        Some(head.as_ref()),
        &cancellation,
        None,
        &HistoryGraphStyle::for_branches(&branches, &remotes),
    )
    .unwrap();
    let tip = graph.window(0..2, &cancellation).unwrap();
    assert!(tip.rows[0].node_dotted);
    // The edge leaving a local-only commit is on no remote either.
    assert!(tip.rows[0].lanes_next[0].dotted());
    // `feature` tracks `origin/feature` but is a commit ahead of it: its
    // tip and the edge down to the upstream's commit are on no remote.
    assert!(tip.rows[1].node_dotted);
    let remote_col = usize::from(tip.rows[1].node_col);
    assert!(tip.rows[1].lanes_next[remote_col].dotted());

    let window = graph
        .window(CHECKPOINT_STRIDE..count, &cancellation)
        .unwrap();
    // Past a checkpoint, the restored lane keeps its dotted flag.
    let published = &window.rows[0];
    assert!(!published.node_dotted);
    assert!(published.lanes_now[0].dotted());
    assert!(!published.lanes_next[0].dotted());
    // The unpushed edge from `feature` runs past this row in its own lane.
    assert!(published.lanes_next[remote_col].dotted());
    let fork = &window.rows[1];
    assert!(!fork.node_dotted);
    assert!(fork.lanes_now[remote_col].dotted());
    assert!(!fork.lanes_next[0].dotted());
}

#[test]
fn checkpoint_windows_match_continuous_graph_and_attribution() {
    for (linear, width) in [(true, 1), (false, 83), (false, 512)] {
        let count = 4200;
        let mut builder =
            HistoryIndexBuilder::new(HistorySnapshot("graph".into()), LogScope::AllBranches, 20)
                .unwrap();
        let mut commits = Vec::new();
        for row in 0..count {
            let mut parents = Vec::new();
            if row + width < count {
                parents.push(raw(row + width));
            }
            if !linear && row.is_multiple_of(37) && row + 1 < count {
                parents.push(raw(row + 1));
            }
            builder
                .push(&raw(row), parents.iter().map(|id| id.as_slice()), false)
                .unwrap();
            commits.push(Commit {
                id: CommitId(gitcomet_core::hex::encode(&raw(row)).into()),
                parent_ids: parents
                    .iter()
                    .map(|id| CommitId(gitcomet_core::hex::encode(id).into()))
                    .collect(),
                summary: Arc::from("commit"),
                author: Arc::from("author"),
                time: std::time::UNIX_EPOCH,
            });
        }
        let index = builder.finish(&CancellationToken::new()).unwrap();
        let branches = vec![
            branch("main", commits[0].id.clone()),
            branch("feature", commits[35].id.clone()),
        ];
        let graph = IndexedGraph::build(
            index,
            &branches,
            &[],
            &[],
            Some("main"),
            Some(commits[0].id.as_ref()),
            &CancellationToken::new(),
        )
        .unwrap();
        let request = HistoryBaseCacheRequest {
            repo_id: RepoId(1),
            history_scope: LogScope::AllBranches,
            log_source: 0,
            history_author_filter: None,
            history_focus: Default::default(),
            head_branch_rev: 0,
            detached_head_commit: None,
            head_branch_target: Some(commits[0].id.clone()),
            branches_rev: 0,
            remote_branches: Default::default(),
            stashes_rev: 0,
            graph_style: Default::default(),
        };
        let page = LogPage {
            commits,
            next_cursor: None,
        };
        let theme = AppTheme::gitcomet_dark();
        let base = build_history_base_cache(
            request.clone(),
            &page,
            theme,
            Some("main"),
            &branches,
            &[],
            &[],
        );
        let decorations = build_history_decoration_cache(
            HistoryDecorationCacheRequest {
                base_request: request,
                head_branch_rev: 0,
                detached_head_commit: None,
                branches_rev: 0,
                remote_branches: Default::default(),
                tags_rev: 0,
            },
            &page,
            &base,
            Some("main"),
            &branches,
            &[],
            &[],
        );
        for start in [0, 900, 1023, 1024, 2047, 3071, 4100] {
            let end = (start + 150).min(count);
            let window = graph.window(start..end, &CancellationToken::new()).unwrap();
            assert_eq!(
                window.rows.as_ref(),
                &base.graph_rows[start..end],
                "linear={linear} start={start}"
            );
            for anchor in [0, 35, 1025, 3700] {
                use crate::view::rows::history_graph_paint as paint;
                for branch_color in [
                    None,
                    Some(preferred_color(b"feature")),
                    Some(preferred_color(b"another")),
                ] {
                    let color = branch_color.unwrap_or(base.graph_rows[anchor].node_color_ix);
                    let expected = paint::selected_lane_at(&base.graph_rows, anchor, color);
                    let actual = graph
                        .selected_lane(anchor, branch_color, start, &CancellationToken::new())
                        .unwrap();
                    assert_eq!(
                        actual,
                        expected.map(|lane| lane.relative_to(start)),
                        "anchor={anchor} window={start} branch={branch_color:?}"
                    );
                }
            }
            for (ix, label) in window.labels.iter().enumerate() {
                let expected = decorations.row_vms[start + ix]
                    .lane_branch
                    .and_then(|ix| decorations.branch_names.get(ix as usize));
                assert_eq!(
                    label.as_ref(),
                    expected,
                    "linear={linear} row={}",
                    start + ix
                );
            }
        }
        assert_eq!(graph.checkpoints.len(), count.div_ceil(CHECKPOINT_STRIDE));
    }
}

/// A history of mostly plain rows among merges, roots, branch heads and
/// stashes, whose second parents the graph hides.
fn mixed_history(count: usize, width: usize, seed: u64) -> HistoryIndexHandle {
    let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut below = |limit: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 11) as usize % limit
    };
    let mut builder =
        HistoryIndexBuilder::new(HistorySnapshot("mixed".into()), LogScope::AllBranches, 20)
            .unwrap();
    for row in 0..count {
        let stash = row % 97 == 5 && row + 3 < count;
        let mut parents: Vec<usize> = Vec::new();
        if stash {
            parents.extend([row + 3, row + 1]);
        } else if row % 97 == 6 && row + 2 < count {
            parents.push(row + 2);
        } else {
            let wanted = match below(20) {
                0 => 0,
                1 | 2 => 2,
                3 => 3,
                _ => 1,
            };
            for _ in 0..wanted {
                let parent = row + 1 + below(width);
                if parent < count && !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
        }
        let parents: Vec<_> = parents.into_iter().map(raw).collect();
        builder
            .push(&raw(row), parents.iter().map(|id| id.as_slice()), stash)
            .unwrap();
    }
    builder.finish(&CancellationToken::new()).unwrap()
}

#[test]
fn plain_rows_build_the_graph_the_general_path_builds() {
    use crate::view::history_graph::PLAIN_STEPS_OFF;
    let cancel = CancellationToken::new();
    let id = |row: usize| CommitId(gitcomet_core::hex::encode(&raw(row)).into());
    let branch = |name: &str, row: usize| Branch {
        name: name.into(),
        target: id(row),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    };
    for (seed, width) in [(1, 1), (2, 3), (3, 12), (4, 60)] {
        let count = 5_000;
        let index = mixed_history(count, width, seed);
        let branches = [
            branch("main", 0),
            branch("feature", 40),
            branch("topic", 1_500),
        ];
        // Everything a graph keeps and shows, built with or without the
        // plain steps.
        let shown = |general_only: bool| {
            PLAIN_STEPS_OFF.set(general_only);
            let graph = IndexedGraph::build(
                index.clone(),
                &branches,
                &[],
                &[],
                Some("main"),
                Some(id(0).as_ref()),
                &cancel,
            )
            .unwrap();
            let windows: Vec<_> = [0, 700, 1_023, 1_024, 2_500, 4_900]
                .into_iter()
                .map(|start| {
                    let window = graph.window(start..start + 90, &cancel).unwrap();
                    (window.rows.to_vec(), window.labels.to_vec())
                })
                .collect();
            // Labels alone, over rows a first window already painted: a
            // rebuild whose branches keep their names, and so their lane
            // colours, keeps the lanes' geometry. A rename recolours.
            let retracked = [
                branch("main", 0),
                branch("feature", 40),
                Branch {
                    upstream: Some(gitcomet_core::domain::Upstream {
                        remote: "origin".into(),
                        branch: "topic".into(),
                    }),
                    ..branch("topic", 1_500)
                },
            ];
            let reused = IndexedGraph::build_reusing(
                index.clone(),
                &retracked,
                &[],
                &[],
                Some("main"),
                Some(id(0).as_ref()),
                &cancel,
                Some(&graph),
            )
            .unwrap();
            let capture = gitcomet_core::history_perf::capture();
            let again = reused
                .window(4_900..4_990, &cancel)
                .unwrap()
                .labels
                .to_vec();
            let painted =
                gitcomet_core::history_perf::count(gitcomet_core::history_perf::Work::PaintRow);
            drop(capture);
            assert_eq!(painted, 0, "the labels alone are worked out");
            PLAIN_STEPS_OFF.set(false);
            let spans = graph.lane_spans.clone();
            let checkpoints = format!("{:?}", graph.checkpoints);
            (graph, (checkpoints, spans, windows, again))
        };
        let (graph, plain) = shown(false);
        let (_, general) = shown(true);
        assert!(plain == general, "seed={seed} width={width}");

        // The plain steps are what built a good part of it.
        let mut state = graph.checkpoints[1].restore();
        let taken = (1_024..2_048)
            .filter(|&row| {
                let plain = graph.plain_step(row, &mut state).is_some();
                if !plain {
                    graph.step(row, &mut state, false);
                }
                plain
            })
            .count();
        assert!(taken > 250, "seed={seed} width={width}: {taken}");
    }
}

/// The lane through a branch tip takes the tip's colour from there on, in
/// every scope. A current-branch scope forks nothing at the tip; with all
/// branches shown the checked-out branch's lane does the same.
#[test]
fn the_lane_through_a_branch_tip_takes_its_colour_in_every_scope() {
    let cancel = CancellationToken::new();
    for scope in [LogScope::FullReachable, LogScope::AllBranches] {
        let mut builder =
            HistoryIndexBuilder::new(HistorySnapshot("tip-colours".into()), scope, 20).unwrap();
        let count = 6;
        for row in 0..count {
            let parent = (row + 1 < count).then(|| raw(row + 1));
            builder
                .push(&raw(row), parent.iter().map(|id| id.as_slice()), false)
                .unwrap();
        }
        let index = builder.finish(&cancel).unwrap();
        let branch = |name: &str, row: usize| Branch {
            name: name.into(),
            target: index.commit_id(row).unwrap(),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        };
        let branches = [branch("feature", 0), branch("dev", 2)];
        let head = index.commit_id(0).unwrap();
        let colors = crate::view::lane_colors::BranchLaneColors::new(&branches, &[]);
        let dev = colors.local("dev").unwrap();
        let feature = colors.local("feature").unwrap();
        let graph = IndexedGraph::build(
            index,
            &branches,
            &[],
            &[],
            Some("feature"),
            Some(head.as_ref()),
            &cancel,
        )
        .unwrap();
        let window = graph.window(0..count, &cancel).unwrap();
        let colours: Vec<_> = window.rows.iter().map(|row| row.node_color_ix).collect();
        assert_eq!(colours, [feature, feature, dev, dev, dev, dev], "{scope:?}");
        assert!(
            window
                .rows
                .iter()
                .all(|row| row.node_col == 0 && row.joins_in.is_empty()),
            "{scope:?}: one lane, nothing forked beside it"
        );
    }
}

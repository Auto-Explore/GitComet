use super::*;
use gitcomet_core::history_index::HistoryIndexBuilder;
use gitcomet_core::services::HistorySnapshot;

fn raw(row: usize) -> [u8; 20] {
    let mut raw = [0u8; 20];
    raw[..8].copy_from_slice(&(row as u64 + 1).to_be_bytes());
    raw
}

fn merge_graph(rows: &[&[usize]]) -> IndexedGraph {
    let cancellation = CancellationToken::new();
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot("merge-side".into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    for (row, parents) in rows.iter().enumerate() {
        let parents = parents.iter().copied().map(raw).collect::<Vec<_>>();
        builder
            .push(&raw(row), parents.iter().map(|id| id.as_slice()), false)
            .unwrap();
    }
    let index = builder.finish(&cancellation).unwrap();
    let head = index.commit_id(0).unwrap();
    let branches = [branch("dev", head.clone())];
    let mut style = HistoryGraphStyle::for_branches(&branches, &[]);
    // Give each side parent the same colour. A reused column cannot be
    // distinguished by colour alone, even though dev wins at each join.
    for &side in rows.iter().flat_map(|parents| parents.iter().skip(1)) {
        style
            .tip_colors
            .by_commit
            .insert(index.commit_id(side).unwrap().0, 6);
    }
    IndexedGraph::build_styled_reusing(
        index,
        &branches,
        &[],
        &[],
        Some("dev"),
        Some(head.as_ref()),
        &cancellation,
        None,
        &style,
    )
    .unwrap()
}

#[test]
fn a_merge_side_lane_does_not_claim_the_merge_tip_in_the_sidebar() {
    use crate::view::rows::history_graph_paint as paint;
    let cancellation = CancellationToken::new();
    let graph = merge_graph(&[&[2, 1], &[3], &[3], &[]]);
    let window = graph.window(0..4, &cancellation).unwrap();
    let side = paint::selected_lane_at(&window.rows, &graph.routes, 1, None).unwrap();
    assert_eq!(
        graph.selected_lane(1, None, 1, &cancellation).unwrap(),
        Some(side.clone().relative_to(1))
    );
    assert!(side.covers(
        0,
        usize::from(window.rows[1].node_col),
        window.rows[1].node_color_ix
    ));
    let selected = history_lane_selection(Some(side), Some("dev"), |_| {
        panic!("the merge tip belongs to the other lane")
    })
    .unwrap();
    assert_eq!(selected.branch, None);
}

#[test]
fn sidebar_commit_icons_follow_the_graph_even_outside_the_selected_window() {
    use crate::view::lane_colors::{LaneTone, lane_rgba};

    let cancellation = CancellationToken::new();
    let graph = merge_graph(&[&[2, 1], &[2], &[4, 3], &[5], &[5], &[]]);
    let rows = graph.window(0..6, &cancellation).unwrap().rows;
    let theme = AppTheme::gitcomet_dark();
    assert_eq!(rows[1].node_color_ix, rows[3].node_color_ix);
    for anchor in [0, 1, 3] {
        let lane = graph
            .selected_lane(anchor, None, 4, &cancellation)
            .unwrap()
            .unwrap();
        let icons = graph.commit_lanes.select(Some(&lane), &Default::default());
        let absolute = lane.relative_to(0);
        for (row, node) in rows.iter().enumerate() {
            let id = graph.projection.commit_id(row).unwrap();
            let selected = absolute.covers(row, usize::from(node.node_col), node.node_color_ix);
            let tone = if selected {
                LaneTone::Full
            } else {
                LaneTone::Washed
            };
            assert_eq!(
                icons.commit_color(theme, &id),
                Some(lane_rgba(theme, node.node_color_ix, tone)),
                "selected row {anchor}, icon for row {row}"
            );
            assert_eq!(icons.branch_tone(&id, node.node_color_ix), Some(tone));
        }
    }
}

#[test]
fn sidebar_lanes_stay_compact_when_first_parent_chains_interleave() {
    let rows = 100_000;
    let fixture = IndexedHistoryFixture::new(rows, 64, 20);
    // Include the existing spans. The lookup must cost less than a byte per row.
    assert!(
        fixture.lane_span_bytes() < rows,
        "{} bytes",
        fixture.lane_span_bytes()
    );
}

#[test]
fn distant_ref_lookups_need_no_graph_walk_or_window() {
    use gitcomet_core::history_perf::{self, Work};

    let theme = AppTheme::gitcomet_light();
    let cancellation = CancellationToken::new();
    for (width, hash_len) in [(1, 20), (17, 32)] {
        let fixture = IndexedHistoryFixture::new(5000, width, hash_len);
        let graph = &fixture.graph;
        let icons = graph.commit_lanes.select(None, &Default::default());
        let rows = graph.window(4093..4101, &cancellation).unwrap().rows;
        fixture.clear_window();
        let _capture = history_perf::capture();
        for (ix, row) in rows.iter().enumerate() {
            let id = graph.projection.commit_id(4093 + ix).unwrap();
            assert_eq!(
                icons.commit_color(theme, &id),
                Some(history_graph::lane_color(theme, row.node_color_ix))
            );
        }
        assert_eq!(history_perf::count(Work::GraphTransition), 0);
        assert_eq!(history_perf::count(Work::PaintRow), 0);
        let known = graph.projection.commit_id(4093).unwrap();
        drop(fixture);
        assert!(icons.commit_color(theme, &known).is_none());
    }
}

#[test]
fn a_merge_selects_its_parents_across_windows_and_stops_before_the_next_side_lane() {
    let cancellation = CancellationToken::new();
    let graph = merge_graph(&[&[2, 1], &[2], &[4, 3], &[5], &[5], &[]]);
    let rows = graph.window(0..6, &cancellation).unwrap().rows;
    for (anchor, branch, other) in [(0, 1, 3), (2, 3, 1)] {
        let cached = graph.lane_for_row(anchor, &rows[anchor], None);
        for ix in [0, 2, branch, other, 4] {
            let row = &rows[ix];
            let col = usize::from(row.node_col);
            assert_eq!(cached.covers(ix, col, row.node_color_ix), ix != other);
            let window = graph
                .selected_lane(anchor, None, ix, &cancellation)
                .unwrap()
                .unwrap();
            assert_eq!(window.covers(0, col, row.node_color_ix), ix != other);
        }
    }
}

#[test]
fn selecting_a_merge_stops_at_the_direct_parent_on_a_long_side_branch() {
    use crate::view::rows::history_graph_paint as paint;
    let cancellation = CancellationToken::new();
    let graph = merge_graph(&[&[2, 1], &[3], &[4], &[5], &[5], &[]]);
    let rows = graph.window(0..6, &cancellation).unwrap().rows;
    assert_eq!(rows[1].node_col, rows[3].node_col);
    let page = paint::selected_lane_at(&rows, &graph.routes, 0, None).unwrap();
    assert_eq!(page, graph.lane_for_row(0, &rows[0], None));
    for (ix, row) in rows.iter().enumerate().take(5) {
        let col = usize::from(row.node_col);
        let expected = ix != 3;
        assert_eq!(
            page.covers(ix, col, row.node_color_ix),
            expected,
            "row {ix}"
        );
        let window = graph
            .selected_lane(0, None, ix, &cancellation)
            .unwrap()
            .unwrap();
        assert_eq!(
            window.covers(0, col, row.node_color_ix),
            expected,
            "window {ix}"
        );
    }
}

#[test]
fn a_side_lane_reused_by_the_next_merge_starts_a_new_selection() {
    use crate::view::rows::history_graph_paint as paint;
    let cancellation = CancellationToken::new();
    let graph = merge_graph(&[&[2, 1], &[2], &[4, 3], &[5], &[5], &[]]);
    let rows = graph.window(0..6, &cancellation).unwrap().rows;
    assert_eq!(rows[1].node_col, rows[3].node_col);
    assert_eq!(rows[1].node_color_ix, rows[3].node_color_ix);
    for (anchor, other) in [(1, 3), (3, 1)] {
        let page = paint::selected_lane_at(&rows, &graph.routes, anchor, None).unwrap();
        let col = usize::from(rows[anchor].node_col);
        let color = rows[anchor].node_color_ix;
        assert!(page.covers(anchor, col, color));
        assert!(!page.covers(other, col, color));
        let cached = graph.lane_for_row(anchor, &rows[anchor], None);
        assert_eq!(cached, page);
        let offscreen = graph
            .selected_lane(anchor, None, other, &cancellation)
            .unwrap();
        assert_eq!(offscreen, Some(page.relative_to(other)));
    }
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
fn detached_worktrees_on_unlabelled_commits_keep_their_tone_outside_the_window() {
    let cancel = CancellationToken::new();
    let mut builder = HistoryIndexBuilder::new(
        HistorySnapshot("detached-worktree".into()),
        LogScope::AllBranches,
        20,
    )
    .unwrap();
    // Two unrelated roots that happen to hash to the same lane colour.
    for id in [raw(1), raw(278)] {
        builder
            .push(&id, std::iter::empty::<&[u8]>(), false)
            .unwrap();
    }
    let index = builder.finish(&cancel).unwrap();
    let graph = IndexedGraph::build(index, &[], &[], &[], None, None, &cancel).unwrap();
    let rows = graph.window(0..2, &cancel).unwrap().rows;
    assert_eq!(rows[0].node_color_ix, rows[1].node_color_ix);
    let detached = graph.projection.commit_id(1).unwrap();
    for anchor in [0, 1] {
        let selection = graph
            .selected_lane(anchor, None, 0, &cancel)
            .unwrap()
            .unwrap();
        let visible = selection.primary_at(1, rows[1].node_col).is_some();
        assert_eq!(visible, anchor == 1);
        assert_eq!(
            graph.commit_lanes.on_lane(&detached, &selection),
            Some(visible)
        );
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
                    graph.commit_lanes.on_lane(&branches[1].target, &selection),
                    Some(anchor != 2),
                    "the sidebar badge follows the branch even when its tip is offscreen"
                );
                for (offset, row) in rows[start..].iter().enumerate() {
                    let highlighted = selection.primary_at(offset, row.node_col);
                    let expected = if anchor == 2 {
                        start + offset == 2
                    } else {
                        matches!(start + offset, 3 | 4 | 6)
                    };
                    assert_eq!(
                        highlighted == Some(row.node_color_ix),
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
            selected.primary_at(root - start, window.rows[root - start].node_col)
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
fn publishing_a_branch_updates_the_incoming_edge_at_a_saved_checkpoint() {
    let cancel = CancellationToken::new();
    let (index, _) = IndexedHistoryFixture::index(CHECKPOINT_STRIDE + 2, 1, 20);
    let head = index.commit_id(0).unwrap();
    let branches = [branch("main", head.clone())];
    let build = |remotes: &[RemoteBranch], previous: Option<&IndexedGraph>| {
        IndexedGraph::build_reusing(
            index.clone(),
            &branches,
            remotes,
            &[],
            Some("main"),
            Some(head.as_ref()),
            &cancel,
            previous,
        )
        .unwrap()
    };
    let remote = RemoteBranch {
        remote: "origin".into(),
        name: "main".into(),
        target: head.clone(),
    };
    let local = build(&[], None);
    let published = build(&[remote], Some(&local));
    let incoming_is_dotted = |graph: &IndexedGraph| {
        let window = graph
            .window(CHECKPOINT_STRIDE..CHECKPOINT_STRIDE + 1, &cancel)
            .unwrap();
        window.rows[0].lanes_now[0].dotted()
    };
    assert!(incoming_is_dotted(&local));
    assert!(!incoming_is_dotted(&published));
}

#[test]
fn checkpoint_windows_match_continuous_graph_and_attribution() {
    for (linear, width) in [(true, 1), (true, 2), (false, 83), (false, 512)] {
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
            if width == 2 && row == 33 {
                parents.push(raw(count));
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
        let mut branches = vec![
            branch("main", commits[0].id.clone()),
            branch("feature", commits[35].id.clone()),
        ];
        let mut anchors = vec![0, 35, 1025, 3700];
        if width > gitcomet_ui_kit::theme::GRAPH_LANE_PALETTE_SIZE {
            for (ix, commit) in commits.iter().take(66).enumerate().skip(1) {
                if ix != 35 {
                    branches.push(Branch {
                        name: format!("topic-{ix:02}"),
                        target: commit.id.clone(),
                        ..branches[1].clone()
                    });
                }
            }
            anchors.extend(1..66);
        }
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
        let graph_columns = base
            .graph_rows
            .iter()
            .map(|row| row.lanes_now.len().max(row.lanes_next.len()))
            .max()
            .unwrap();
        assert_eq!(graph.lane_spans.columns.len(), graph_columns);
        assert_eq!(graph.routes, base.graph_routes);
        if linear {
            // The main lane recolours in place. A tip reached in a
            // parallel lane still forks into the next free column.
            assert_eq!(graph_columns, if width == 1 { 1 } else { width + 1 });
        }
        if width == 2 {
            assert!(base.graph_rows[33].is_merge);
            assert_ne!(
                base.graph_rows[33].node_color_ix,
                base.graph_rows[35].node_color_ix
            );
        }
        let decorations = build_history_decoration_cache(
            HistoryDecorationCacheRequest {
                branch_colors: Default::default(),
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
            for &anchor in &anchors {
                use crate::view::rows::history_graph_paint as paint;
                for branch in [
                    None,
                    Some(preferred_color(b"feature")),
                    Some(preferred_color(b"another")),
                ] {
                    let expected = paint::selected_lane_at(
                        &base.graph_rows,
                        &base.graph_routes,
                        anchor,
                        branch,
                    );
                    if branch.is_none() {
                        assert_eq!(
                            expected
                                .as_ref()
                                .unwrap()
                                .primary_at(anchor, base.graph_rows[anchor].node_col),
                            Some(base.graph_rows[anchor].node_color_ix)
                        );
                    }
                    let actual = graph
                        .selected_lane(anchor, branch, start, &CancellationToken::new())
                        .unwrap();
                    assert_eq!(
                        actual,
                        expected.map(|lane| lane.relative_to(start)),
                        "anchor={anchor} window={start} branch={branch:?}"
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
fn indexed_and_paged_selection_agree_when_head_and_merge_lanes_change_columns() {
    use crate::view::rows::history_graph_paint as paint;
    let cancel = CancellationToken::new();
    for (seed, width) in [(1, 2), (2, 5), (3, 12), (4, 60)] {
        let index = mixed_history(256, width, seed);
        let branches = [
            branch("main", index.commit_id(35).unwrap()),
            branch("feature", index.commit_id(0).unwrap()),
        ];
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
            let rows = graph
                .window(0..graph.projection.len(), &cancel)
                .unwrap()
                .rows;
            let hidden = index.commit_id(6).unwrap();
            assert_eq!(graph.commit_lanes.node(&hidden), None);
            for (ix, row) in rows.iter().enumerate() {
                let id = graph.projection.commit_id(ix).unwrap();
                assert_eq!(
                    graph.commit_lanes.node(&id),
                    Some(history_graph::LanePoint {
                        row: ix as u32,
                        col: row.node_col,
                        color: row.node_color_ix,
                    })
                );
                let page = paint::selected_lane_at(&rows, &graph.routes, ix, None).unwrap();
                assert_eq!(
                    graph.lane_for_row(ix, row, None),
                    page,
                    "seed={seed} width={width} branch={} row={ix}",
                    head.name
                );
                assert!(
                    page.covers(ix, usize::from(row.node_col), row.node_color_ix),
                    "seed={seed} width={width} branch={} row={ix}",
                    head.name
                );
            }
        }
    }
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
            let routes = graph.routes.clone();
            (graph, (checkpoints, spans, routes, windows, again))
        };
        let (graph, plain) = shown(false);
        let (_, general) = shown(true);
        assert!(plain == general, "seed={seed} width={width}");

        // The plain steps are what built a good part of it.
        let mut state = graph.checkpoints[1].restore();
        let taken = (1_024..2_048)
            .filter(|&row| {
                let plain = graph.plain_step(row, &mut state, None, None).is_some();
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

use super::*;
use crate::{
    ConflictBlock, ConflictNavTargetId, ConflictSplitRowIndex, ThreeWayVisibleOptions,
    build_three_way_visible_projection_with_options,
    build_three_way_visible_projection_with_resolved_flags,
};
use MergeMarkerKind::*;
use MergeMarkerTarget::{Change, Display, Navigation};
use gitcomet_core::merge::AlignedRun;

fn alignment(runs: &[(usize, AlignedRunKind)]) -> ThreeWayAlignedMap {
    let mut start = 0;
    let runs = runs
        .iter()
        .map(|&(len, kind)| {
            let range = start..start + len;
            start += len;
            AlignedRun {
                base: range.clone(),
                ours: range.clone(),
                theirs: range,
                kind,
            }
        })
        .collect::<Vec<_>>();
    ThreeWayAlignedMap::from_alignment(&runs)
}

fn target(rows: Range<usize>, display: Option<usize>, unresolved: bool) -> ConflictNavTarget {
    ConflictNavTarget {
        id: ConflictNavTargetId::Region(rows.start),
        order: rows.start,
        aligned_rows: Some(rows),
        region_index: None,
        display_conflict_index: display,
        is_delta: true,
        original_conflict: false,
        unresolved,
    }
}

fn marker(visible: Range<usize>, kind: MergeMarkerKind, target: MergeMarkerTarget) -> MergeMarker {
    MergeMarker {
        visible,
        kind,
        target,
    }
}

fn block(resolved: bool) -> ConflictSegment {
    ConflictSegment::Block(ConflictBlock {
        resolved,
        ..ConflictBlock::unresolved("a", "b")
    })
}

#[test]
fn aligned_changes_retain_exact_targets_and_sides_across_long_gaps() {
    use AlignedRunKind::*;
    let aligned = alignment(&[
        (1_000_000, Unchanged),
        (1, OursChanged),
        (1, TheirsChanged),
        (2, BothSame),
        (6, Conflict),
        (3, OursChanged),
        (1_000_000, Unchanged),
    ]);
    let ranges = [1_000_004..1_000_006, 1_000_006..1_000_011];
    let targets = [
        target(1_000_000..1_000_001, None, false),
        target(1_000_001..1_000_002, None, false),
        target(ranges[0].clone(), Some(0), true),
        target(ranges[1].clone(), Some(1), false),
    ];
    let projection = build_three_way_visible_projection_with_resolved_flags(
        aligned.aligned_len(),
        &ranges,
        &[false, true],
        false,
    );
    let mut actual = Vec::new();
    visit_aligned_markers(
        &aligned,
        &projection,
        &ranges,
        &[block(false), block(true)],
        &targets,
        |m| actual.push(m),
    );
    assert_eq!(
        actual,
        [
            marker(1_000_000..1_000_001, Local, Navigation(0)),
            marker(1_000_001..1_000_002, Remote, Navigation(1)),
            marker(1_000_002..1_000_004, Both, Change),
            marker(1_000_004..1_000_006, Unresolved, Navigation(2)),
            marker(1_000_006..1_000_011, Resolved, Navigation(3)),
            marker(1_000_011..1_000_013, Local, Change),
        ]
    );
    assert_eq!(Local.combine(Remote), Both);
    assert_eq!(Both.combine(Resolved), Resolved);
    assert_eq!(Unresolved.combine(Resolved), Unresolved);
}

#[test]
fn folds_and_adjacent_resolved_summaries_keep_their_own_targets() {
    use AlignedRunKind::*;
    let aligned = alignment(&[
        (4, OursChanged),
        (1, TheirsChanged),
        (45, Unchanged),
        (6, Conflict),
        (50, Unchanged),
        (4, Conflict),
    ]);
    let ranges = [50..52, 52..56, 106..110];
    let targets = [
        target(0..4, None, false),
        target(4..5, None, false),
        target(50..52, Some(0), false),
        target(52..56, Some(1), false),
        target(106..110, Some(2), true),
    ];
    let projection = build_three_way_visible_projection_with_options(
        aligned.aligned_len(),
        &ranges,
        &[true, true, false],
        ThreeWayVisibleOptions {
            hide_resolved: true,
            collapse_context: true,
            ..Default::default()
        },
    );
    let mut actual = Vec::new();
    visit_aligned_markers(
        &aligned,
        &projection,
        &ranges,
        &[block(true), block(true), block(false)],
        &targets,
        |m| actual.push(m),
    );
    let first = projection.visible_index_for_conflict(&ranges, 0).unwrap();
    let end = projection.len();
    assert_eq!(
        actual,
        [
            marker(0..1, Local, Navigation(0)),
            marker(0..1, Remote, Navigation(1)),
            marker(first..first + 1, Resolved, Navigation(2)),
            marker(first + 1..first + 2, Resolved, Navigation(3)),
            marker(end - 4..end, Unresolved, Navigation(4)),
        ]
    );
}

#[test]
fn identity_alignment_uses_display_ranges_when_original_positions_are_unavailable() {
    let ranges = [2..4, 17..19];
    let targets = [
        ConflictNavTarget {
            aligned_rows: None,
            ..target(0..0, Some(0), false)
        },
        ConflictNavTarget {
            original_conflict: true,
            ..target(10..12, None, false)
        },
        target(17..19, Some(1), true),
    ];
    let projection =
        build_three_way_visible_projection_with_resolved_flags(20, &ranges, &[true, false], false);
    let mut actual = Vec::new();
    visit_aligned_markers(
        &ThreeWayAlignedMap::default(),
        &projection,
        &ranges,
        &[block(true), block(false)],
        &targets,
        |m| actual.push(m),
    );
    assert_eq!(
        actual,
        [
            marker(2..4, Resolved, Navigation(0)),
            marker(10..12, Resolved, Navigation(1)),
            marker(17..19, Unresolved, Navigation(2)),
        ]
    );
}

#[test]
fn split_markers_skip_hidden_blocks_and_keep_nav_indices() {
    let segments = [
        ConflictSegment::Text("before\n".into()),
        ConflictSegment::Block(ConflictBlock {
            resolved: true,
            ..ConflictBlock::unresolved("a\nb\n", "x\n")
        }),
        ConflictSegment::Text("between\n".into()),
        ConflictSegment::Block(ConflictBlock::unresolved("x\n", "z\ny\n")),
        ConflictSegment::Text("after\n".into()),
    ];
    let index = ConflictSplitRowIndex::new(&segments, 2);
    let targets = [
        target(50..52, Some(0), false),
        target(60..61, None, false),
        target(70..72, Some(1), true),
    ];
    let markers = |hide| {
        let projection = TwoWaySplitProjection::new(&index, &segments, hide);
        let mut actual = Vec::new();
        visit_split_markers(&projection, &segments, &targets, |m| actual.push(m));
        actual
    };
    assert_eq!(
        markers(false),
        [
            marker(1..3, Resolved, Navigation(0)),
            marker(4..6, Unresolved, Navigation(2))
        ]
    );
    assert_eq!(markers(true), [marker(2..4, Unresolved, Navigation(2))]);
}

#[test]
fn an_empty_conflict_does_not_consume_the_following_change() {
    let aligned = alignment(&[
        (5, AlignedRunKind::Unchanged),
        (1, AlignedRunKind::TheirsChanged),
    ]);
    let targets = [target(5..5, Some(0), true), target(5..6, None, false)];
    let projection = build_three_way_visible_projection_with_resolved_flags(6, &[], &[], false);
    let mut actual = Vec::new();
    visit_aligned_markers(&aligned, &projection, &[], &[], &targets, |m| {
        actual.push(m)
    });
    assert_eq!(
        actual,
        [
            marker(5..6, Unresolved, Navigation(0)),
            marker(5..6, Remote, Navigation(1)),
        ]
    );
}

#[test]
fn a_split_region_preserves_unresolved_subchunks_even_when_the_parent_is_resolved() {
    let aligned = alignment(&[(4, AlignedRunKind::Conflict)]);
    let ranges = [0..1, 1..4];
    let segments = [block(true), block(false)];
    let targets = [target(0..4, Some(0), false)];
    let index = ConflictSplitRowIndex::new(&segments, 2);
    for hide in [false, true] {
        let projection = build_three_way_visible_projection_with_resolved_flags(
            4,
            &ranges,
            &[true, false],
            hide,
        );
        let mut actual = Vec::new();
        visit_aligned_markers(&aligned, &projection, &ranges, &segments, &targets, |m| {
            actual.push(m)
        });
        assert_eq!(
            actual,
            [
                marker(0..1, Resolved, Navigation(0)),
                marker(1..4, Unresolved, Display(1))
            ]
        );
        let split = TwoWaySplitProjection::new(&index, &segments, hide);
        actual.clear();
        visit_split_markers(&split, &segments, &targets, |m| actual.push(m));
        if hide {
            assert_eq!(actual, [marker(0..1, Unresolved, Display(1))]);
        } else {
            assert_eq!(
                actual,
                [
                    marker(0..1, Resolved, Navigation(0)),
                    marker(1..2, Unresolved, Display(1))
                ]
            );
        }
    }
}

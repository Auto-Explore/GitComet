use super::*;
use crate::merge::{ConflictStyle, MergeStrategy, render_merge_plan};

fn row(a: bool, b: bool, c: bool, equal_ab: bool, equal_ac: bool, equal_bc: bool) -> AlignedRow {
    AlignedRow {
        a: a.then_some(0),
        b: b.then_some(0),
        c: c.then_some(0),
        equal_ab,
        equal_ac,
        equal_bc,
        ..AlignedRow::default()
    }
}

#[test]
fn builds_plan_for_an_empty_side_against_a_large_base() {
    // Planning must stay linear here: a trace-storing search at depth 30_000
    // would allocate over a gigabyte before the plan exists.
    let base: String = (0..30_000).map(|line| format!("line {line}\n")).collect();
    let mut local = base.clone();
    local.push_str("local tail\n");

    let budget = InteractiveMergePlanBudget::default();
    assert!(interactive_merge_plan_is_practical(
        Some(&base),
        &local,
        "",
        budget
    ));

    let plan = try_build_interactive_merge_plan_with_optional_base(
        Some(&base),
        &local,
        "",
        &MergeOptions::default(),
        budget,
    )
    .expect("empty remote side should still produce a plan");
    assert_eq!(plan.source_lines(MergeSource::C).len(), 0);
    assert_eq!(plan.source_lines(MergeSource::B).len(), 30_001);
}

#[test]
fn classifies_every_three_way_merge_detail() {
    use MergeBlockClassification as Kind;

    let cases = [
        (row(false, false, false, false, false, false), Kind::Default),
        (row(true, true, true, true, true, true), Kind::NoChange),
        (row(true, true, true, false, true, false), Kind::BChanged),
        (row(true, true, true, true, false, false), Kind::CChanged),
        (row(true, true, true, false, false, false), Kind::BCChanged),
        (
            row(true, true, true, false, false, true),
            Kind::BCChangedAndEqual,
        ),
        (row(true, false, true, false, true, false), Kind::BDeleted),
        (row(true, true, false, true, false, false), Kind::CDeleted),
        (
            row(true, false, false, false, false, false),
            Kind::BCDeleted,
        ),
        (
            row(true, true, false, false, false, false),
            Kind::BChangedCDeleted,
        ),
        (
            row(true, false, true, false, false, false),
            Kind::CChangedBDeleted,
        ),
        (row(false, true, false, false, false, false), Kind::BAdded),
        (row(false, false, true, false, false, false), Kind::CAdded),
        (row(false, true, true, false, false, false), Kind::BCAdded),
        (
            row(false, true, true, false, false, true),
            Kind::BCAddedAndEqual,
        ),
    ];

    for (row, expected) in cases {
        assert_eq!(classify_three_way(&row).classification, expected);
    }
}

#[test]
fn manual_alignment_pairs_lines_the_automatic_diff_leaves_unmatched() {
    let (local, remote) = ("x\ny\n", "y\nx\n");
    let options = MergeOptions::default();

    let automatic = build_merge_plan_with_optional_base(None, local, remote, &options);
    assert_eq!(
        automatic
            .rows
            .iter()
            .map(|row| (row.a, row.b))
            .collect::<Vec<_>>(),
        vec![(Some(0), None), (Some(1), Some(0)), (None, Some(1))],
        "the automatic alignment anchors the shared line and strands the rest"
    );

    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(ManualAlignment::two_input(0..1, 0..1)));
    let pinned = build_merge_plan_with_alignments(None, local, remote, &options, &alignments);

    assert_eq!(
        pinned
            .rows
            .iter()
            .map(|row| (row.a, row.b))
            .collect::<Vec<_>>(),
        vec![(Some(0), Some(0)), (Some(1), Some(1))],
        "the pin forces the first lines onto one row, and the rest follows"
    );
    assert!(!pinned.rows[0].equal_ab);
}

#[test]
fn manual_alignment_survives_the_trim_pass() {
    // The automatic alignment keeps the first `x` and drops the second.
    // Pinning the second one makes the first the deleted occurrence, and
    // the trim pass must not quietly pull it back.
    let base = "a\nx\nb\nx\nc\n";
    let local = "a\nx\nb\nc\n";
    let options = MergeOptions::default();

    let automatic = build_merge_plan(base, local, base, &options);
    assert!(
        automatic
            .rows
            .iter()
            .any(|row| row.a == Some(1) && row.b == Some(1)),
        "without help the first occurrence is the one that survives"
    );

    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(ManualAlignment::new(3..4, 1..2, 3..4)));
    let pinned = build_merge_plan_with_alignments(Some(base), local, base, &options, &alignments);

    assert!(
        pinned
            .rows
            .iter()
            .any(|row| row.a == Some(3) && row.b == Some(1) && row.equal_ab),
        "the pinned occurrence shares a row with the local line"
    );
    assert!(
        pinned
            .rows
            .iter()
            .all(|row| row.a != Some(1) || row.b.is_none()),
        "the first occurrence is now the unmatched one"
    );
}

#[test]
fn a_three_way_pin_pulls_every_source_onto_the_pinned_row() {
    // Pinning base 0 against theirs 1 offsets the contributors by a line.
    // The trim pass has to land all three on one row: its cursors must skip
    // the rows the pin pushed into an earlier segment rather than stall on
    // them, which would leave the pinned lines scattered.
    let base = "base one\nbase two\nmiddle\nbase three\n";
    let local = "ours one\nours two\nmiddle\nours three\n";
    let remote = "theirs one\ntheirs two\nmiddle\ntheirs three\n";

    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(ManualAlignment::new(0..1, 0..1, 1..2)));
    let plan = build_merge_plan_with_alignments(
        Some(base),
        local,
        remote,
        &MergeOptions::default(),
        &alignments,
    );

    assert_eq!(
        plan.rows
            .iter()
            .map(|row| (row.a, row.b, row.c))
            .collect::<Vec<_>>(),
        vec![
            (None, None, Some(0)),
            (Some(0), Some(0), Some(1)),
            (Some(1), Some(1), None),
            (Some(2), Some(2), Some(2)),
            (Some(3), Some(3), Some(3)),
        ],
        "the pinned lines share a row and the displaced remote line stands alone"
    );
}

#[test]
fn a_pin_survives_the_contributor_alignment_pass() {
    // The contributor pass hoists B lines toward the head of the list, which
    // used to rip a pinned local line off its pinned row. The pass is kept
    // only when the pins survive it, so the pin wins either way.
    let base = "base one\nbase two\nmiddle\nbase three\n";
    let local = "ours one\nours two\nmiddle\nours three\n";
    let remote = "theirs one\ntheirs two\nmiddle\ntheirs three\n";

    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(ManualAlignment::new(0..1, 0..1, 1..2)));

    for align_contributors in [false, true] {
        let options = MergeOptions {
            align_contributors,
            ..MergeOptions::default()
        };
        let plan =
            build_merge_plan_with_alignments(Some(base), local, remote, &options, &alignments);
        assert!(
            plan.rows
                .iter()
                .any(|row| row.a == Some(0) && row.b == Some(0) && row.c == Some(1)),
            "pinned base/local/remote lines must share a row \
                 (align_contributors={align_contributors}): {:?}",
            plan.rows
                .iter()
                .map(|row| (row.a, row.b, row.c))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn an_empty_alignment_list_leaves_the_plan_untouched() {
    let (base, local, remote) = (
        "one\ntwo\nthree\n",
        "one\nlocal\nthree\n",
        "one\ntwo\nremote\n",
    );
    let options = MergeOptions {
        align_contributors: true,
        ..MergeOptions::default()
    };

    assert_eq!(
        build_merge_plan_with_alignments(
            Some(base),
            local,
            remote,
            &options,
            &ManualAlignmentList::new(),
        )
        .rows,
        build_merge_plan(base, local, remote, &options).rows
    );
}

#[test]
fn a_stale_alignment_entry_constrains_nothing() {
    let (base, local, remote) = ("one\ntwo\n", "one\nlocal\n", "one\nremote\n");
    let options = MergeOptions::default();

    // One text that is shorter now is enough.
    for entry in [
        ManualAlignment::new(40..41, 0..1, 0..1),
        ManualAlignment::new(0..1, 40..41, 0..1),
        ManualAlignment::new(0..1, 0..1, 40..41),
    ] {
        let mut alignments = ManualAlignmentList::new();
        assert!(alignments.insert(entry.clone()));
        assert_eq!(
            build_merge_plan_with_alignments(Some(base), local, remote, &options, &alignments).rows,
            build_merge_plan(base, local, remote, &options).rows,
            "{entry:?} was recorded against text that has since changed"
        );
    }
}

#[test]
fn the_alignment_list_orders_entries_and_rejects_conflicting_ones() {
    let mut alignments = ManualAlignmentList::new();

    assert!(alignments.insert(ManualAlignment::new(10..12, 10..11, 10..14)));
    assert!(
        alignments.insert(ManualAlignment::new(2..3, 2..3, 2..3)),
        "an entry entirely ahead of the first is accepted"
    );
    assert_eq!(
        alignments
            .iter()
            .map(|entry| entry.base.start)
            .collect::<Vec<_>>(),
        vec![2, 10],
        "entries stay in source order regardless of insertion order"
    );

    assert!(
        !alignments.insert(ManualAlignment::new(11..13, 20..21, 20..21)),
        "an entry overlapping an existing one in any source is rejected"
    );
    assert!(
        !alignments.insert(ManualAlignment::new(20..21, 0..1, 20..21)),
        "an entry that interleaves with an existing one is rejected"
    );
    assert!(
        !alignments.insert(ManualAlignment::new(5..5, 5..5, 5..5)),
        "an entry pinning nothing is rejected"
    );
    assert_eq!(alignments.len(), 2);
}

#[test]
fn an_empty_pinned_range_aligns_lines_against_nothing() {
    let (local, remote) = ("keep\ndrop\n", "keep\n");
    let options = MergeOptions::default();

    let mut alignments = ManualAlignmentList::new();
    assert!(alignments.insert(ManualAlignment::two_input(0..1, 0..0)));
    let plan = build_merge_plan_with_alignments(None, local, remote, &options, &alignments);

    assert_eq!(
        plan.rows
            .iter()
            .map(|row| (row.a, row.b))
            .collect::<Vec<_>>(),
        vec![(Some(0), None), (Some(1), Some(0))],
        "pinning `keep` against an empty range forces it off the shared row"
    );
}

#[test]
fn contributor_alignment_anchors_identical_changed_lines() {
    let base = "start\nbase one\nbase two\nend\n";
    let local = "start\nlocal\nshared\nend\n";
    let remote = "start\nshared\nremote\nend\n";

    let without = build_merge_plan(
        base,
        local,
        remote,
        &MergeOptions {
            align_contributors: false,
            ..MergeOptions::default()
        },
    );
    let with = build_merge_plan(
        base,
        local,
        remote,
        &MergeOptions {
            align_contributors: true,
            ..MergeOptions::default()
        },
    );

    let shared_aligned = |plan: &MergePlan| {
        plan.rows
            .iter()
            .any(|row| row.b == Some(2) && row.c == Some(1) && row.equal_bc)
    };
    assert!(!shared_aligned(&without));
    assert!(shared_aligned(&with));
}

#[test]
fn contributor_alignment_scales_for_large_mostly_equal_inputs() {
    const LINE_COUNT: usize = 20_001;
    let base_lines = (0..LINE_COUNT)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>();
    let mut local_lines = base_lines.clone();
    let mut remote_lines = base_lines.clone();
    local_lines[LINE_COUNT / 2] = "local change".to_owned();
    remote_lines[LINE_COUNT / 2] = "remote change".to_owned();

    let base = base_lines.join("\n");
    let local = local_lines.join("\n");
    let remote = remote_lines.join("\n");
    let plan = build_merge_plan(
        &base,
        &local,
        &remote,
        &MergeOptions {
            align_contributors: true,
            ..MergeOptions::default()
        },
    );

    assert_eq!(plan.rows.len(), LINE_COUNT);
    assert_eq!(plan.unresolved_count(), 1);
}

#[test]
fn contributor_alignment_cannot_discard_a_one_sided_edit() {
    let base = "a\na\nb\n";
    let local = "b\na\n";
    let remote = base;

    for options in [
        MergeOptions::default(),
        MergeOptions {
            align_contributors: true,
            ..MergeOptions::default()
        },
    ] {
        let plan = build_merge_plan(base, local, remote, &options);
        let result = render_merge_plan(&plan, &options);
        assert_eq!(result.output, local);
        assert_eq!(result.conflict_count, 0);
    }
}

#[test]
fn interactive_budget_rejects_inputs_over_its_line_limit() {
    let budget = InteractiveMergePlanBudget { max_total_lines: 6 };
    let plan = |remote: &str| {
        try_build_interactive_merge_plan_with_optional_base(
            Some("one\ntwo\n"),
            "one\nlocal\n",
            remote,
            &MergeOptions::default(),
            budget,
        )
    };
    assert!(plan("one\nremote\n").is_some());
    assert!(plan("one\nremote\nthree\n").is_none());
}

#[test]
fn selections_keep_their_order_and_replace_manual_content() {
    let options = MergeOptions::default();
    let mut plan = build_merge_plan("base\n", "local\n", "remote\n", &options);
    let conflict = plan.original_conflict_block_indices()[0];
    assert_eq!(plan.unresolved_block_indices(), &[conflict]);

    assert!(plan.replace_selection(conflict, [MergeSource::B, MergeSource::C].into()));
    assert_eq!(render_merge_plan(&plan, &options).output, "local\nremote\n");

    assert!(plan.replace_selection(conflict, [MergeSource::C, MergeSource::B].into()));
    assert_eq!(render_merge_plan(&plan, &options).output, "remote\nlocal\n");

    assert!(plan.set_manual_content(conflict, "manual\n".to_owned()));
    assert_eq!(render_merge_plan(&plan, &options).output, "manual\n");
    assert!(plan.replace_selection(conflict, MergeSource::B.into()));
    assert!(plan.blocks[conflict].manual_content.is_none());
    assert_eq!(render_merge_plan(&plan, &options).output, "local\n");
    assert!(plan.unresolved_block_indices().is_empty());

    assert!(plan.replace_selection(conflict, OrderedSelection::new()));
    assert_eq!(plan.unresolved_block_indices(), &[conflict]);
}

#[test]
fn optional_base_uses_true_two_input_markers_and_source_mapping() {
    let options = MergeOptions {
        style: ConflictStyle::Diff3,
        strategy: MergeStrategy::Normal,
        ..MergeOptions::default()
    };
    let mut plan = build_merge_plan_with_optional_base(None, "local\n", "remote\n", &options);
    assert!(!plan.has_base());
    assert_eq!(plan.local_source(), MergeSource::A);
    assert_eq!(plan.remote_source(), MergeSource::B);
    let conflict = plan.original_conflict_block_indices()[0];
    assert!(!plan.replace_selection(
        conflict,
        OrderedSelection::from_sources([MergeSource::A, MergeSource::C]),
    ));

    let output = render_merge_plan(&plan, &options).output;
    assert!(output.contains("<<<<<<<"));
    assert!(output.contains("======="));
    assert!(output.contains(">>>>>>>"));
    assert!(!output.contains("|||||||"));
}

#[test]
fn whitespace_metadata_marks_exact_and_equivalent_lines_separately() {
    let plan = build_merge_plan(
        "value = 1\n",
        "value=1\n",
        "value  =  1\n",
        &MergeOptions::default(),
    );
    let row = plan.rows.first().expect("one aligned row");
    assert!(!row.equal_ab);
    assert!(!row.equal_ac);
    assert!(!row.equal_bc);
    assert!(row.whitespace_equal_ab);
    assert!(row.whitespace_equal_ac);
    assert!(row.whitespace_equal_bc);
    assert!(plan.blocks.iter().any(|block| block.whitespace_conflict));
}

#[test]
fn navigation_sets_are_distinct_and_resolution_sensitive() {
    let mut plan = build_merge_plan(
        "one\ntwo\nthree\n",
        "ONE\ntwo\nlocal\n",
        "one\nTWO\nremote\n",
        &MergeOptions::default(),
    );
    let deltas = plan.delta_block_indices();
    let original = plan.original_conflict_block_indices();
    assert!(deltas.len() > original.len());
    assert_eq!(plan.unresolved_block_indices(), original.as_slice());

    let conflict = original[0];
    plan.replace_selection(conflict, MergeSource::B.into());
    assert_eq!(plan.original_conflict_block_indices(), original);
    assert!(plan.unresolved_block_indices().is_empty());
}

/// Which lines of the inputs end up in the same row, as in KDiff3.
#[test]
fn lines_that_stand_for_each_other_share_a_row() {
    let rows = |base: Option<&str>, local: &str, remote: &str| {
        let plan =
            build_merge_plan_with_optional_base(base, local, remote, &MergeOptions::default());
        let number = |line: Option<usize>| line.map_or("-".to_string(), |line| line.to_string());
        let rows = plan.rows.iter().map(|row| match base {
            Some(_) => [row.a, row.b, row.c].map(number).concat(),
            None => [row.a, row.b].map(number).concat(),
        });
        rows.collect::<Vec<_>>().join(" ")
    };

    // One line changed into two by one side, and one line changed by both.
    assert_eq!(
        rows(
            Some("a\nb\nc\nd\ne\n"),
            "a\nB1\nB2\nc\nd\nE-ours\n",
            "a\nb\nc\nd\nE-theirs\n",
        ),
        "000 111 -2- 232 343 454"
    );
    // The local side kept a line below its new ones. The remote side has four
    // new lines there, and the third one shares the row of the kept line.
    assert_eq!(
        rows(
            Some("ctx\nreturn SLA\n"),
            "ctx\nif critical:\n    return 2x\nreturn SLA\n",
            "ctx\nthreshold = SLA\nif blocked:\n    half\nreturn threshold\n",
        ),
        "000 -11 -22 133 --4"
    );
    // The remote side kept a line that the local one changed.
    assert_eq!(
        rows(
            Some("ctx\ndone = len\nreturn round(done)\n"),
            "ctx\nfinished = len\nreturn round(finished)\n",
            "ctx\nactive = [t]\ndone = len\ndenom = len or 1\nreturn round(denom)\n",
        ),
        "000 -11 122 2-3 --4"
    );
    // Lines that both sides rewrote stand beside each other one by one.
    let rewritten = |name: &str| {
        let lines = (0..7).map(|line| format!("const_{line} = {name}\n"));
        format!("ctx\n{}rest\n", lines.collect::<String>())
    };
    assert_eq!(
        rows(
            Some(&rewritten("base")),
            &rewritten("ours"),
            &rewritten("theirs")
        ),
        "000 111 222 333 444 555 666 777 888"
    );

    // Without a base.
    assert_eq!(
        rows(
            None,
            "a\nours-only\nb\nreplaced-o\nc\n",
            "a\nb\nreplaced-t\nc\ntheirs-only\n",
        ),
        "00 1- 21 32 43 -4"
    );
    assert_eq!(
        rows(None, "ctx\no1\no2\nrest\n", "ctx\nt1\nt2\nt3\nt4\nrest\n"),
        "00 11 22 -3 -4 35"
    );
    assert_eq!(rows(None, "", "added\n"), "-0");
    assert_eq!(rows(None, "gone\n", ""), "0-");
}

#[test]
fn aligned_lines_inside_a_conflict_are_one_of_their_own() {
    let texts = |three_way: bool| {
        let text = |side: &str| format!("a\n{side}1\n{side}2\n{side}3\nz\n");
        (three_way.then(|| text("b")), text("l"), text("r"))
    };
    for (three_way, alignment, expected) in [
        (
            true,
            ManualAlignment::new(2..3, 2..3, 3..4),
            vec!["b1|l1|r1", "||r2", "b2|l2|r3", "b3|l3|"],
        ),
        (
            false,
            ManualAlignment::two_input(1..2, 3..4),
            vec!["|r1r2", "l1|r3", "l2l3|"],
        ),
    ] {
        let (base, local, remote) = texts(three_way);
        let mut alignments = ManualAlignmentList::new();
        assert!(alignments.insert(alignment));
        let options = MergeOptions::default();
        let base = base.as_deref();
        let whole = build_merge_plan_with_optional_base(base, &local, &remote, &options);
        assert_eq!(whole.delta_block_indices().len(), 1);
        let plan = build_merge_plan_with_alignments(base, &local, &remote, &options, &alignments);
        let sources = match three_way {
            true => vec![MergeSource::A, MergeSource::B, MergeSource::C],
            false => vec![MergeSource::A, MergeSource::B],
        };
        let blocks = plan.delta_block_indices().into_iter().map(|index| {
            let block = &plan.blocks[index];
            let text = |&source: &MergeSource| plan.block_source_lines(block, source).concat();
            sources.iter().map(text).collect::<Vec<_>>().join("|")
        });
        assert_eq!(
            blocks.collect::<Vec<_>>(),
            expected,
            "three_way: {three_way}"
        );
    }
}

/// Numbers that are the same for the same seed.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % limit
    }

    /// One of a few lines, so that most of them repeat.
    fn line(&mut self) -> &'static str {
        ["{", "}", "", "x", "y", " x", "same", "other"][self.below(8)]
    }

    /// `lines` with some of them changed, removed or added.
    fn edited(&mut self, lines: &[&'static str]) -> Vec<&'static str> {
        let mut edited = Vec::new();
        for &line in lines {
            match self.below(8) {
                0 => {}
                1 => edited.push(self.line()),
                2 => edited.extend([self.line(), line]),
                _ => edited.push(line),
            }
        }
        edited
    }

    fn range(&mut self, count: usize) -> Range<usize> {
        let start = self.below(count + 1);
        start..(start + self.below(4)).min(count)
    }
}

#[test]
fn every_line_keeps_its_place_around_an_alignment() {
    const SOURCES: [MergeSource; 3] = [MergeSource::A, MergeSource::B, MergeSource::C];
    for seed in 0..5_000 {
        let mut random = Random::new(seed);
        let count = random.below(16);
        let base: Vec<_> = (0..count).map(|_| random.line()).collect();
        let (local, remote) = (random.edited(&base), random.edited(&base));
        let has_base = random.below(4) > 0;
        let mut alignments = ManualAlignmentList::new();
        for _ in 0..1 + random.below(4) {
            alignments.insert(ManualAlignment::new(
                random.range(if has_base { base.len() } else { 0 }),
                random.range(local.len()),
                random.range(remote.len()),
            ));
        }
        let options = MergeOptions {
            align_contributors: random.below(2) == 0,
            ..MergeOptions::default()
        };
        let text = |lines: &[&str]| {
            lines
                .iter()
                .map(|line| format!("{line}\n"))
                .collect::<String>()
        };
        let plan = build_merge_plan_with_alignments(
            has_base.then(|| text(&base)).as_deref(),
            &text(&local),
            &text(&remote),
            &options,
            &alignments,
        );
        let rows: Vec<_> = plan.rows.iter().map(|row| (row.a, row.b, row.c)).collect();
        for source in SOURCES {
            let lines = plan.rows.iter().filter_map(|row| row.line(source));
            assert!(
                lines.eq(0..plan.source_lines(source).len()),
                "seed {seed}, {source:?}: {rows:?}"
            );
        }
        // Lines above an alignment, in it and below it are neither beside each
        // other nor in one block.
        for alignment in alignments.iter() {
            for block in &plan.blocks {
                let lines = plan.rows[block.rows.clone()]
                    .iter()
                    .flat_map(|row| SOURCES.map(|source| Some((row.line(source)?, source))));
                let mut places = lines.flatten().map(|(line, source)| {
                    let own = alignment.source_range(source, has_base);
                    (line >= own.start, line >= own.end)
                });
                let first = places.next();
                assert!(
                    places.all(|place| Some(place) == first),
                    "seed {seed}, {alignment:?}: {rows:?}, {block:?}"
                );
            }
        }
    }
}

use super::*;
use crate::file_diff::split_lines;
use crate::merge::{ManualAlignmentList, build_merge_plan_with_alignments, render_merge_plan};

/// A small deterministic generator, so that a failing case can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Text that repeats itself about as much as source code does.
fn code_line(line: usize) -> String {
    match line % 12 {
        0 => format!("fn handler_{line}(input: &Request) -> Result<Response> {{"),
        1 => format!(
            "    let value_{line} = input.field_{}.parse::<u64>()?;",
            line % 97
        ),
        2 => format!("    let limit = {};", line % 64),
        3 => "    if value == 0 {".to_owned(),
        4 => "        return Ok(Response::empty());".to_owned(),
        5 => "    }".to_owned(),
        6 => format!("    store.insert(\"key_{line}\", value_{line});"),
        7 => format!("    log::debug!(\"handled {line}\");"),
        8 => "    Ok(Response::ok())".to_owned(),
        9 => "}".to_owned(),
        10 => String::new(),
        _ => format!("// section {line}"),
    }
}

/// Change, remove or add a few lines at about one line in `every`.
fn edited(base: &[String], every: usize, side: &str, random: &mut Random) -> Vec<String> {
    let mut lines = Vec::with_capacity(base.len());
    let mut skipped = 0;
    for (index, line) in base.iter().enumerate() {
        if skipped > 0 {
            skipped -= 1;
            continue;
        }
        if random.below(every) > 0 {
            lines.push(line.clone());
            continue;
        }
        match random.below(5) {
            0 => lines.push(format!("{line} // {side} {index}")),
            1 => lines.push(format!("  {line}")),
            2 => skipped = random.below(3),
            3 => {
                lines.push(line.clone());
                let first = random.below(12);
                lines.extend((first..first + 1 + random.below(6)).map(code_line));
            }
            _ => {
                lines.push(format!("{side} replacement {index}"));
                skipped = random.below(4);
            }
        }
    }
    lines
}

fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

struct Inputs {
    base: String,
    local: String,
    remote: String,
}

fn inputs(line_count: usize, every: usize, seed: u64) -> Inputs {
    let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ (seed + 1).wrapping_mul(0x2545_f491_4f6c_dd1d));
    let base: Vec<String> = (0..line_count).map(code_line).collect();
    let local = edited(&base, every, "local", &mut random);
    let remote = edited(&base, every, "remote", &mut random);
    Inputs {
        base: text(&base),
        local: text(&local),
        remote: text(&remote),
    }
}

fn with_lines<R>(
    inputs: &Inputs,
    three_way: bool,
    run: impl FnOnce(SourceLines<'_, '_>) -> R,
) -> R {
    let base = split_lines(&inputs.base);
    let local = split_lines(&inputs.local);
    let remote = split_lines(&inputs.remote);
    run(if three_way {
        SourceLines {
            a: &base,
            b: &local,
            c: &remote,
            three_way,
        }
    } else {
        SourceLines {
            a: &local,
            b: &remote,
            c: &[],
            three_way,
        }
    })
}

/// Align inputs the way large ones are aligned.
fn align_by_region(lines: SourceLines<'_, '_>, options: &MergeOptions) -> Vec<AlignedRow> {
    let mut rows = Vec::new();
    align_rows(lines, &lines.whole(), options, &mut rows);
    rows
}

fn assert_complete(rows: &[AlignedRow], lines: SourceLines<'_, '_>) {
    for (source, expected) in [
        (MergeSource::A, lines.a.len()),
        (MergeSource::B, lines.b.len()),
        (MergeSource::C, lines.c.len()),
    ] {
        assert!(
            rows.iter()
                .filter_map(|row| row.line(source))
                .eq(0..expected),
            "every line of {source:?} has one row, in order"
        );
    }
}

#[test]
fn scattered_edits_align_as_they_do_in_whole_files() {
    let options = MergeOptions::default();
    let mut same = 0;
    for seed in 0..100 {
        let inputs = inputs(600, 60, seed);
        for three_way in [true, false] {
            with_lines(&inputs, three_way, |lines| {
                let by_region = align_by_region(lines, &options);
                assert_complete(&by_region, lines);
                let whole = super::super::align_rows(
                    lines,
                    LineMatching::new(options.diff_algorithm),
                    options.align_contributors,
                );
                same += usize::from(by_region == whole);
            });
        }
    }
    // An edit between repeated lines has more than one right place, and the
    // search over a whole file sometimes picks another one because of an edit
    // far away from it.
    assert!(same >= 195, "only {same} of 200 plans are the same");
}

#[test]
fn dense_edits_share_one_region_and_keep_every_line() {
    let options = MergeOptions::default();
    for seed in 0..20 {
        let inputs = inputs(600, 3, seed);
        for three_way in [true, false] {
            with_lines(&inputs, three_way, |lines| {
                assert_complete(&align_by_region(lines, &options), lines);
            });
        }
    }
}

#[test]
fn hunks_of_both_sides_join_when_their_context_touches() {
    let hunk = |before: Range<u32>, after: Range<u32>| Hunk { before, after };
    // B removes line 20 and adds two lines at 60. C changes line 28, whose
    // context reaches the removal, and line 70, whose context does not reach
    // the addition.
    let b = [hunk(20..21, 20..20), hunk(60..60, 59..61)];
    let c = [hunk(28..29, 28..29), hunk(70..71, 70..71)];
    assert_eq!(
        join_hunks(&b, Some(&c), 72),
        vec![
            Region {
                a: 16..33,
                b: 16..32,
                c: 16..33,
            },
            Region {
                a: 56..64,
                b: 55..65,
                c: 56..64,
            },
            Region {
                a: 66..72,
                b: 67..73,
                c: 66..72,
            },
        ]
    );
    assert_eq!(
        join_hunks(&b[..1], None, 72),
        vec![Region {
            a: 16..25,
            b: 16..24,
            c: 0..0,
        }]
    );
}

#[test]
fn large_files_merge_as_their_changed_parts_do() {
    // One conflict and one edit per side, thousands of lines apart.
    let unchanged = |from: usize| (from..from + 4_000).map(code_line).collect::<Vec<_>>();
    let file = |first: &str, second: &str, third: &str| {
        let mut lines = unchanged(0);
        lines.push(first.to_owned());
        lines.extend(unchanged(12_000));
        lines.push(second.to_owned());
        lines.extend(unchanged(24_000));
        lines.push(third.to_owned());
        text(&lines)
    };
    let base = file("one", "two", "three");
    let local = file("local one", "two", "local three");
    let remote = file("one", "remote two", "remote three");
    let options = MergeOptions::default();
    let plan = build_merge_plan_with_alignments(
        Some(&base),
        &local,
        &remote,
        &options,
        &ManualAlignmentList::new(),
    );
    assert_eq!(plan.unresolved_count(), 1);
    let merged = render_merge_plan(&plan, &options).output;
    let conflict = "<<<<<<<\nlocal three\n=======\nremote three\n>>>>>>>";
    assert_eq!(merged, file("local one", "remote two", conflict));
}

#[test]
fn a_pin_holds_in_a_large_file() {
    // The remote file moved `target` three lines down, below new lines that
    // the search would rather leave unmatched.
    let mut base: Vec<String> = (0..4_000).map(code_line).collect();
    base[2_000] = "target".to_owned();
    let mut remote = base.clone();
    remote.splice(
        2_000..2_000,
        ["new one", "new two", "new three"].map(str::to_owned),
    );
    let inputs = Inputs {
        base: text(&base),
        local: text(&base),
        remote: text(&remote),
    };
    let mut pins = ManualAlignmentList::new();
    assert!(pins.insert(ManualAlignment::new(
        2_000..2_001,
        2_000..2_001,
        2_001..2_002
    )));
    let row_of_target = |pins: &ManualAlignmentList| {
        with_lines(&inputs, true, |lines| {
            assert!(is_large(lines));
            let plan = build_merge_plan_with_alignments(
                Some(&inputs.base),
                &inputs.local,
                &inputs.remote,
                &MergeOptions::default(),
                pins,
            );
            assert_complete(&plan.rows, lines);
            let mut rows = plan.rows.into_iter();
            rows.find(|row| row.a == Some(2_000)).unwrap()
        })
    };
    assert_eq!(row_of_target(&ManualAlignmentList::new()).c, Some(2_003));
    let pinned = row_of_target(&pins);
    assert_eq!((pinned.b, pinned.c), (Some(2_000), Some(2_001)));
}

#[test]
fn unrelated_large_files_are_one_conflict() {
    let side =
        |name: &str| -> String { (0..20_000).map(|line| format!("{name} {line}\n")).collect() };
    let plan = build_merge_plan_with_alignments(
        Some(&side("base")),
        &side("local"),
        &side("remote"),
        &MergeOptions::default(),
        &ManualAlignmentList::new(),
    );
    assert_eq!(plan.unresolved_count(), 1);
    assert_eq!(plan.rows.len(), 20_000);
}

// Timing probe: `cargo test --release -p gitcomet-core --lib -- --ignored --nocapture timing_`
#[test]
#[ignore = "timing probe"]
fn timing_plan_of_large_files() {
    for (line_count, every) in [(33_000, 60), (33_000, 8), (100_000, 200), (1_000_000, 400)] {
        let inputs = inputs(line_count, every, 1);
        let started = std::time::Instant::now();
        let plan = build_merge_plan_with_alignments(
            Some(&inputs.base),
            &inputs.local,
            &inputs.remote,
            &MergeOptions::default(),
            &ManualAlignmentList::new(),
        );
        println!(
            "timing {line_count} lines, an edit every {every}: {:?} for {} rows, {} blocks and {} conflicts",
            started.elapsed(),
            plan.rows.len(),
            plan.blocks.len(),
            plan.unresolved_count(),
        );
    }
}

#[test]
fn differing_line_ranges_leave_out_the_lines_both_texts_have() {
    let ranges = |left: &str, right: &str| differing_line_ranges(left.lines(), right.lines());
    assert_eq!(ranges("", ""), []);
    assert_eq!(ranges("a\nb\n", "a\nb"), []);
    assert_eq!(ranges("", "a\nb\n"), [(0..0, 0..2)]);
    assert_eq!(
        ranges("a\nb\nc\nd\ne\n", "b\nc\nx\ny\ne\nf\n"),
        [(0..1, 0..0), (3..4, 2..4), (5..5, 5..6)]
    );

    for seed in 0..200 {
        let inputs = inputs(300, 9, seed);
        let left: Vec<_> = inputs.base.lines().collect();
        let right: Vec<_> = inputs.local.lines().collect();
        let mut done = (0, 0);
        let end = (left.len()..left.len(), right.len()..right.len());
        let ranges = differing_line_ranges(left.iter().copied(), right.iter().copied());
        for (left_range, right_range) in ranges.into_iter().chain([end]) {
            assert_eq!(
                left[done.0..left_range.start],
                right[done.1..right_range.start],
                "seed {seed}"
            );
            done = (left_range.end, right_range.end);
        }
    }
}

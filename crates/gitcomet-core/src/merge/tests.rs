use super::*;

fn default_opts() -> MergeOptions {
    MergeOptions::default()
}

fn opts_with_labels(ours: &str, base: &str, theirs: &str) -> MergeOptions {
    MergeOptions {
        labels: MergeLabels {
            ours: Some(ours.to_string()),
            base: Some(base.to_string()),
            theirs: Some(theirs.to_string()),
        },
        ..Default::default()
    }
}

fn opts_with_strategy(strategy: MergeStrategy) -> MergeOptions {
    MergeOptions {
        strategy,
        ..Default::default()
    }
}

fn opts_with_style(style: ConflictStyle) -> MergeOptions {
    MergeOptions {
        style,
        ..Default::default()
    }
}

fn render_merge_plan_uncached_for_test(plan: &MergePlan, options: &MergeOptions) -> MergeResult {
    let mut output = String::new();
    let mut conflict_count = 0usize;
    let final_block_is_manual = plan
        .blocks
        .last()
        .is_some_and(|block| block.manual_content.is_some());
    for block in &plan.blocks {
        if let Some(manual) = block.manual_content.as_deref() {
            output.push_str(manual);
            continue;
        }
        if !block.selection.is_empty() {
            for source in block.selection.iter() {
                for line in plan.block_source_lines(block, source) {
                    output.push_str(line);
                    output.push_str(plan.line_ending);
                }
            }
            continue;
        }

        let ours: Vec<Cow<'_, str>> = plan
            .block_source_lines(block, plan.local_source())
            .into_iter()
            .map(Cow::Borrowed)
            .collect();
        let theirs: Vec<Cow<'_, str>> = plan
            .block_source_lines(block, plan.remote_source())
            .into_iter()
            .map(Cow::Borrowed)
            .collect();
        let base = plan.block_ancestor_lines(block);
        emit_conflict_markers(
            &mut output,
            &ours,
            &theirs,
            &base,
            options,
            plan.line_ending,
        );
        conflict_count += 1;
    }
    if !final_block_is_manual {
        apply_trailing_newline_decision(
            &mut output,
            plan.base.as_deref(),
            &plan.local,
            &plan.remote,
        );
    }
    MergeResult {
        output,
        conflict_count,
    }
}

#[test]
fn final_manual_content_controls_its_trailing_newline() {
    let options = MergeOptions::default();
    let mut plan = build_merge_plan("base", "local", "remote", &options);
    let conflict = plan.original_conflict_block_indices()[0];

    assert!(plan.set_manual_content(conflict, "local\n".to_owned()));
    assert_eq!(render_merge_plan(&plan, &options).output, "local\n");

    assert!(plan.set_manual_content(conflict, "local".to_owned()));
    assert_eq!(render_merge_plan(&plan, &options).output, "local");

    assert!(plan.set_manual_content(conflict, "local\r\n".to_owned()));
    assert_eq!(render_merge_plan(&plan, &options).output, "local\r\n");
}

#[test]
fn cached_line_renderer_matches_uncached_many_small_blocks() {
    let mut base = String::new();
    let mut local = String::new();
    let mut remote = String::new();
    for index in 0..256 {
        base.push_str(&format!("context-{index}\nbase-{index}\n"));
        local.push_str(&format!("context-{index}\nlocal-{index}\n"));
        remote.push_str(&format!("context-{index}\nremote-{index}\n"));
    }
    let options = MergeOptions {
        style: ConflictStyle::Diff3,
        ..MergeOptions::default()
    };
    let plan = build_merge_plan(&base, &local, &remote, &options);
    assert!(
        plan.original_conflict_block_indices().len() > 200,
        "fixture should exercise many independently rendered blocks",
    );
    assert_eq!(
        render_merge_plan(&plan, &options),
        render_merge_plan_uncached_for_test(&plan, &options),
    );
}

// -----------------------------------------------------------------------
// Identity and clean merge
// -----------------------------------------------------------------------

#[test]
fn merging_three_identical_sides_is_clean_and_unchanged() {
    let text = "line1\nline2\nline3\n";
    let result = merge_file(text, text, text, &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, text);
}

#[test]
fn merge_nonoverlapping_clean() {
    let base = "line1\nline2\nline3\n";
    let ours = "LINE1\nline2\nline3\n";
    let theirs = "line1\nline2\nLINE3\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "LINE1\nline2\nLINE3\n");
}

#[test]
fn merge_nonoverlapping_additions() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nbbb\nccc\nours_added\n";
    let theirs = "theirs_added\naaa\nbbb\nccc\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "theirs_added\naaa\nbbb\nccc\nours_added\n");
}

// -----------------------------------------------------------------------
// Conflict detection and marker format
// -----------------------------------------------------------------------

#[test]
fn merge_overlapping_conflict() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nOURS\nccc\n";
    let theirs = "aaa\nTHEIRS\nccc\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(!result.is_clean());
    assert_eq!(result.conflict_count, 1);
    assert!(result.output.contains("<<<<<<<"));
    assert!(result.output.contains("======="));
    assert!(result.output.contains(">>>>>>>"));
    assert!(result.output.contains("OURS"));
    assert!(result.output.contains("THEIRS"));
}

#[test]
fn merge_conflict_markers_with_labels() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nOURS\nccc\n";
    let theirs = "aaa\nTHEIRS\nccc\n";
    let opts = opts_with_labels("local", "ancestor", "remote");
    let result = merge_file(base, ours, theirs, &opts);
    assert!(!result.is_clean());
    assert!(result.output.contains("<<<<<<< local"));
    assert!(result.output.contains(">>>>>>> remote"));
}

#[test]
fn merge_delete_vs_modify_conflict() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\n";
    let theirs = "aaa\nBBB\nccc\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(!result.is_clean());
}

// -----------------------------------------------------------------------
// Conflict resolution strategies
// -----------------------------------------------------------------------

#[test]
fn merge_ours_strategy() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nOURS\nccc\n";
    let theirs = "aaa\nTHEIRS\nccc\n";
    let result = merge_file(base, ours, theirs, &opts_with_strategy(MergeStrategy::Ours));
    assert!(result.is_clean());
    assert_eq!(result.output, "aaa\nOURS\nccc\n");
}

#[test]
fn merge_theirs_strategy() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nOURS\nccc\n";
    let theirs = "aaa\nTHEIRS\nccc\n";
    let result = merge_file(
        base,
        ours,
        theirs,
        &opts_with_strategy(MergeStrategy::Theirs),
    );
    assert!(result.is_clean());
    assert_eq!(result.output, "aaa\nTHEIRS\nccc\n");
}

#[test]
fn merge_union_strategy() {
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nOURS\nccc\n";
    let theirs = "aaa\nTHEIRS\nccc\n";
    let result = merge_file(
        base,
        ours,
        theirs,
        &opts_with_strategy(MergeStrategy::Union),
    );
    assert!(result.is_clean());
    assert!(result.output.contains("OURS"));
    assert!(result.output.contains("THEIRS"));
    // Union: ours comes before theirs.
    let ours_pos = result.output.find("OURS").unwrap();
    let theirs_pos = result.output.find("THEIRS").unwrap();
    assert!(ours_pos < theirs_pos);
}

// -----------------------------------------------------------------------
// Zdiff3 conflict style
// -----------------------------------------------------------------------

#[test]
fn zdiff3_extracts_common_prefix_suffix() {
    // Both sides share prefix "A" and suffix "E" around the conflict.
    let base = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    let ours = "1\n2\n3\n4\nA\nB\nC\nD\nE\n7\n8\n9\n";
    let theirs = "1\n2\n3\n4\nA\nX\nC\nY\nE\n7\n8\n9\n";
    let result = merge_file(base, ours, theirs, &opts_with_style(ConflictStyle::Zdiff3));
    assert!(!result.is_clean());
    // "A" should appear before the conflict marker, not inside.
    let marker_start = result.output.find("<<<<<<<").unwrap();
    let a_positions: Vec<_> = result
        .output
        .match_indices("\nA\n")
        .map(|(pos, _)| pos)
        .collect();
    // At least one "A" occurrence should be before the conflict.
    assert!(
        a_positions.iter().any(|&pos| pos < marker_start),
        "Common prefix 'A' should be before conflict markers"
    );
}

#[test]
fn zdiff3_preserves_base_when_sides_share_added_prefix() {
    // Both sides prepend "A" (a line absent from base) before diverging.
    // The zdiff3 base section must still show the real ancestor line "X",
    // not be trimmed away by the sides' common-prefix length.
    let base = "pre\nX\npost\n";
    let ours = "pre\nA\nO\npost\n";
    let theirs = "pre\nA\nT\npost\n";
    let result = merge_file(base, ours, theirs, &opts_with_style(ConflictStyle::Zdiff3));
    assert!(!result.is_clean());
    let base_marker = result.output.find("|||||||").expect("base marker");
    let sep = result.output[base_marker..]
        .find("=======")
        .expect("separator")
        + base_marker;
    let base_section = &result.output[base_marker..sep];
    assert!(
        base_section.contains("\nX\n"),
        "zdiff3 base section should preserve ancestor line X, got: {base_section:?}"
    );
}

#[test]
fn zdiff3_shows_base_when_prefix_suffix_span_whole_base() {
    // Regression: conflict base region is exactly prefix_len + suffix_len
    // long. The old `len > prefix + suffix` guard emitted an empty base
    // section here; the ancestor lines must be shown.
    let base = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    let ours = "1\n2\n3\n4\nA\nB\nC\nD\nE\n7\n8\n9\n";
    let theirs = "1\n2\n3\n4\nA\nX\nC\nY\nE\n7\n8\n9\n";
    let result = merge_file(base, ours, theirs, &opts_with_style(ConflictStyle::Zdiff3));
    assert!(!result.is_clean());
    let base_marker = result.output.find("|||||||").expect("base marker");
    let sep = result.output[base_marker..]
        .find("=======")
        .expect("separator")
        + base_marker;
    let base_section = &result.output[base_marker..sep];
    assert!(
        base_section.contains("\n5\n6\n"),
        "zdiff3 base section should show ancestor lines 5,6, got: {base_section:?}"
    );
}

// -----------------------------------------------------------------------
// Trailing newline / EOF edge cases
// -----------------------------------------------------------------------

#[test]
fn merge_preserves_trailing_newline() {
    let base = "aaa\nbbb\n";
    let ours = "aaa\nbbb\n";
    let theirs = "aaa\nBBB\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(result.is_clean());
    assert!(result.output.ends_with('\n'));
}

#[test]
fn the_final_newline_is_merged_like_any_other_change() {
    let ends = |last_line, base, ours, theirs| {
        merged_text_ends_with_newline(last_line, base, ours, theirs)
    };
    // Both sides end in the merged last line: whoever changed its newline wins.
    assert!(ends("a", Some("a\n"), "a\n", "a\n"));
    assert!(!ends("a", Some("a\n"), "a", "a"));
    assert!(!ends("a", Some("a\n"), "a", "a\n"));
    assert!(!ends("a", Some("a\n"), "a\n", "a"));
    assert!(ends("a", Some("a"), "a\n", "a"));
    assert!(ends("a", Some("a"), "a", "a\n"));
    // Without a base that says who changed it, ours does.
    assert!(ends("a", None, "a\n", "a"));
    assert!(!ends("a", Some("b\n"), "a", "a\n"));
    // Only one side ends in it, or only the base does.
    assert!(!ends("b", Some("a\n"), "b", "a\n"));
    assert!(!ends("b", Some("a\n"), "a\n", "a\r\nb"));
    assert!(!ends("a", Some("x\na"), "x\n", "y\n"));
    assert!(ends("a", Some("x\na\n"), "x", "y"));
    // A line that no input ends with, such as a conflict marker.
    assert!(ends(">>>>>>> theirs", Some("a"), "b", "c"));
    assert!(ends("a", None, "b", "c"));
}

#[test]
fn merge_no_trailing_newline_when_inputs_lack_it() {
    let base = "aaa";
    let ours = "aaa";
    let theirs = "aaa";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert!(result.is_clean());
    assert!(!result.output.ends_with('\n'));
}

// -----------------------------------------------------------------------
// Multiple conflicts
// -----------------------------------------------------------------------

#[test]
fn merge_multiple_conflicts() {
    let base = "a\nb\nc\nd\ne\n";
    let ours = "A\nb\nC\nd\ne\n";
    let theirs = "X\nb\nY\nd\ne\n";
    let result = merge_file(base, ours, theirs, &default_opts());
    assert_eq!(result.conflict_count, 2);
}

// -----------------------------------------------------------------------
// Empty inputs
// -----------------------------------------------------------------------

#[test]
fn merge_all_empty() {
    let result = merge_file("", "", "", &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "");
}

#[test]
fn merge_base_empty_both_add_same() {
    let result = merge_file("", "added\n", "added\n", &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "added\n");
}

// -----------------------------------------------------------------------
// Identical changes on both sides
// -----------------------------------------------------------------------

#[test]
fn merge_identical_changes_both_sides_resolves_cleanly() {
    // When ours and theirs make the exact same change, the hunk-level
    // short-circuit avoids reconstructing the theirs side entirely.
    let base = "first\nsecond\nthird\n";
    let both = "first\nreplaced\nthird\n";
    let result = merge_file(base, both, both, &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "first\nreplaced\nthird\n");
}

#[test]
fn merge_identical_multi_hunk_changes_resolves_cleanly() {
    let base = "a\nb\nc\nd\ne\n";
    let both = "a\nX\nc\nY\ne\n";
    let result = merge_file(base, both, both, &default_opts());
    assert!(result.is_clean());
    assert_eq!(result.output, "a\nX\nc\nY\ne\n");
}

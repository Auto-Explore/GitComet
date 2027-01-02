use super::marker_parse::conflicts_in;
use super::*;
use crate::merge::{ConflictStyle, build_merge_plan_with_optional_base, render_merge_plan};
use crate::text_utils::{LineEndingDetectionMode, detect_line_ending_from_texts};

/// A conflict between three texts.
fn text_session(base: &str, ours: &str, theirs: &str) -> ConflictSession {
    ConflictSession::from_stage_inputs(
        PathBuf::from("README.md"),
        FileConflictKind::BothModified,
        ConflictPayload::Text(base.into()),
        ConflictPayload::Text(ours.into()),
        ConflictPayload::Text(theirs.into()),
    )
}

// -- ConflictPayload tests --

#[test]
fn decoding_binary_payload_reuses_shared_bytes() {
    use crate::text_format::{SideKind, TextAttributes};
    let bytes: Arc<[u8]> = Arc::from(vec![0, 0, 0xff, 0, 0xff]);
    let (payload, format) = ConflictPayload::decode(
        Some(Arc::clone(&bytes)),
        None,
        SideKind::GitInternal,
        &TextAttributes::default(),
        None,
    );
    assert!(format.unwrap().binary);
    let ConflictPayload::Binary(decoded) = payload else {
        panic!("expected binary")
    };
    assert!(Arc::ptr_eq(&bytes, &decoded));
}

#[test]
fn payload_from_bytes_utf8() {
    let p = ConflictPayload::from_bytes(b"hello".to_vec());
    assert_eq!(p.as_text(), Some("hello"));
    assert_eq!(p.as_bytes(), Some("hello".as_bytes()));
    assert_eq!(p.byte_len(), Some(5));
    assert!(!p.is_binary());
    assert!(!p.is_absent());
}

#[test]
fn payload_from_bytes_binary() {
    let bytes = vec![0xFF, 0xFE, 0x00];
    let p = ConflictPayload::from_bytes(bytes.clone());
    assert!(p.is_binary());
    assert!(p.as_text().is_none());
    assert_eq!(p.as_bytes(), Some(bytes.as_slice()));
    assert_eq!(p.byte_len(), Some(bytes.len()));
}

#[test]
fn an_absent_payload_has_no_text_bytes_or_length() {
    let p = ConflictPayload::Absent;
    assert!(p.is_absent());
    assert!(p.as_text().is_none());
    assert!(p.as_bytes().is_none());
    assert_eq!(p.byte_len(), None);
    assert!(!p.is_binary());
}

#[test]
fn stage_parts_round_trip_text() {
    let text: Arc<str> = Arc::from("hello");
    let p = ConflictPayload::from_stage_parts(None, Some(text.clone()));
    assert_eq!(p.as_text(), Some("hello"));
    let (bytes, text_out) = p.into_stage_parts();
    assert!(bytes.is_none());
    assert_eq!(text_out.as_deref(), Some("hello"));
}

#[test]
fn stage_parts_round_trip_binary() {
    let bytes: Arc<[u8]> = Arc::from(vec![0xFF, 0xFE]);
    let p = ConflictPayload::from_stage_parts(Some(bytes.clone()), None);
    assert!(p.is_binary());
    let (bytes_out, text_out) = p.into_stage_parts();
    assert_eq!(bytes_out.as_deref(), Some([0xFF, 0xFE].as_slice()));
    assert!(text_out.is_none());
}

#[test]
fn stage_parts_round_trip_absent() {
    let p = ConflictPayload::from_stage_parts(None, None);
    assert!(p.is_absent());
    let (bytes, text) = p.into_stage_parts();
    assert!(bytes.is_none());
    assert!(text.is_none());
}

#[test]
fn stage_parts_text_preferred_over_bytes() {
    let text: Arc<str> = Arc::from("hi");
    let bytes: Arc<[u8]> = Arc::from(b"hi".to_vec());
    let p = ConflictPayload::from_stage_parts(Some(bytes), Some(text));
    assert_eq!(p.as_text(), Some("hi"));
    assert!(!p.is_binary());
}

#[test]
fn decoded_payloads_keep_original_bytes_through_stage_parts() {
    use crate::text_format::{SideKind, TextAttributes, TextEncoding};
    for (bytes, encoding, text) in [
        (
            b"caf\xe9\n".as_slice(),
            TextEncoding::WINDOWS_1252,
            "café\n",
        ),
        (
            b"\xef\xbb\xbfcaf\xc3\xa9\n".as_slice(),
            TextEncoding::UTF_8,
            "café\n",
        ),
        (b"\xff\xfea\0\n\0".as_slice(), TextEncoding::UTF_16LE, "a\n"),
        (
            b"\x87\x90\n".as_slice(),
            TextEncoding::from_label("shift_jis").unwrap(),
            "≒\n",
        ),
        (b"bad\xff\n".as_slice(), TextEncoding::UTF_8, "bad�\n"),
    ] {
        let original: Arc<[u8]> = bytes.into();
        let (payload, _) = ConflictPayload::decode(
            Some(original.clone()),
            None,
            SideKind::GitInternal,
            &TextAttributes::default(),
            Some(encoding),
        );
        assert_eq!(payload.as_text(), Some(text));
        assert_eq!(payload.as_bytes(), Some(bytes));
        assert!(!payload.is_binary());
        let shared_text = payload.as_shared_text().unwrap().clone();
        let parts = payload.into_stage_parts();
        let (raw, decoded) = canonicalize_stage_parts(parts.0, parts.1);
        assert!(Arc::ptr_eq(raw.as_ref().unwrap(), &original));
        assert!(Arc::ptr_eq(decoded.as_ref().unwrap(), &shared_text));
        let restored = ConflictPayload::from_stage_parts(raw, decoded);
        assert_eq!(restored.as_bytes(), Some(bytes));
        assert_eq!(restored.as_text(), Some(text));
    }
}

#[test]
fn decoded_utf8_payloads_store_text_once() {
    use crate::text_format::{SideKind, TextAttributes};
    let text: Arc<str> = "café\n".into();
    let (payload, _) = ConflictPayload::decode(
        Some(Arc::from(text.as_bytes())),
        Some(text.clone()),
        SideKind::GitInternal,
        &TextAttributes::default(),
        None,
    );
    let (bytes, decoded) = payload.into_stage_parts();
    assert!(bytes.is_none());
    assert!(Arc::ptr_eq(decoded.as_ref().unwrap(), &text));
    assert!(
        canonicalize_stage_parts(Some(Arc::from(text.as_bytes())), Some(text))
            .0
            .is_none()
    );
}

// -- ConflictResolverStrategy tests --

#[test]
fn strategy_for_both_modified() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::BothModified, false),
        ConflictResolverStrategy::FullTextResolver,
    );
}

#[test]
fn strategy_for_both_added() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::BothAdded, false),
        ConflictResolverStrategy::FullTextResolver,
    );
}

#[test]
fn strategy_for_deleted_by_us() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::DeletedByUs, false),
        ConflictResolverStrategy::TwoWayKeepDelete,
    );
}

#[test]
fn strategy_for_deleted_by_them() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::DeletedByThem, false),
        ConflictResolverStrategy::TwoWayKeepDelete,
    );
}

#[test]
fn strategy_for_added_by_us() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::AddedByUs, false),
        ConflictResolverStrategy::TwoWayKeepDelete,
    );
}

#[test]
fn strategy_for_added_by_them() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::AddedByThem, false),
        ConflictResolverStrategy::TwoWayKeepDelete,
    );
}

#[test]
fn strategy_for_both_deleted() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::BothDeleted, false),
        ConflictResolverStrategy::DecisionOnly,
    );
}

#[test]
fn strategy_binary_overrides_kind() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::BothModified, true),
        ConflictResolverStrategy::BinarySidePick,
    );
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::DeletedByUs, true),
        ConflictResolverStrategy::BinarySidePick,
    );
}

#[test]
fn strategy_for_both_deleted_stays_decision_only_when_binary() {
    assert_eq!(
        ConflictResolverStrategy::for_conflict(FileConflictKind::BothDeleted, true),
        ConflictResolverStrategy::DecisionOnly,
    );
}

// -- Conflict markers --

fn slice_range<'a>(text: &'a str, range: &std::ops::Range<usize>) -> &'a str {
    text.get(range.clone())
        .expect("parser produced invalid byte range")
}

#[test]
fn parse_conflict_marker_ranges_two_way_markers() {
    let merged = "before\n<<<<<<< ours\nlocal 1\n=======\nremote 1\n>>>>>>> theirs\nafter\n";
    let ranges = parse_conflict_marker_ranges(merged, MarkerSize::default());

    assert_eq!(ranges.len(), 3);
    match &ranges[0] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(slice_range(merged, range), "before\n");
        }
        other => panic!("expected leading text segment, got {other:?}"),
    }

    match &ranges[1] {
        ParsedConflictSegmentRanges::Conflict(block) => {
            assert_eq!(
                &merged[block.marker_start..block.marker_end],
                "<<<<<<< ours\nlocal 1\n=======\nremote 1\n>>>>>>> theirs\n"
            );
            assert_eq!(slice_range(merged, &block.ours), "local 1\n");
            assert_eq!(block.base, None);
            assert_eq!(slice_range(merged, &block.theirs), "remote 1\n");
        }
        other => panic!("expected conflict segment, got {other:?}"),
    }

    match &ranges[2] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(slice_range(merged, range), "after\n");
        }
        other => panic!("expected trailing text segment, got {other:?}"),
    }
}

#[test]
fn parse_conflict_marker_ranges_diff3_markers() {
    let merged = "\
<<<<<<< ours
local line
||||||| base
base line
=======
remote line
>>>>>>> theirs
";
    let ranges = parse_conflict_marker_ranges(merged, MarkerSize::default());

    assert_eq!(ranges.len(), 1);
    match &ranges[0] {
        ParsedConflictSegmentRanges::Conflict(block) => {
            assert_eq!(
                &merged[block.marker_start..block.marker_end],
                "<<<<<<< ours\nlocal line\n||||||| base\nbase line\n=======\nremote line\n>>>>>>> theirs\n"
            );
            assert_eq!(slice_range(merged, &block.ours), "local line\n");
            assert_eq!(
                block.base.as_ref().map(|range| slice_range(merged, range)),
                Some("base line\n")
            );
            assert_eq!(slice_range(merged, &block.theirs), "remote line\n");
        }
        other => panic!("expected conflict segment, got {other:?}"),
    }
}

#[test]
fn parse_conflict_marker_ranges_preserve_malformed_no_separator_as_text() {
    let merged = "before\n<<<<<<< ours\nours line 1\nours line 2\n";
    let ranges = parse_conflict_marker_ranges(merged, MarkerSize::default());

    assert_eq!(ranges.len(), 2);
    match &ranges[0] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(slice_range(merged, range), "before\n");
        }
        other => panic!("expected leading text segment, got {other:?}"),
    }
    match &ranges[1] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(
                slice_range(merged, range),
                "<<<<<<< ours\nours line 1\nours line 2\n"
            );
        }
        other => panic!("expected malformed block to remain text, got {other:?}"),
    }
}

#[test]
fn parse_conflict_marker_ranges_preserve_malformed_diff3_missing_end_as_text() {
    let merged = "\
before
<<<<<<< ours
ours
||||||| base
base
=======
theirs
";
    let ranges = parse_conflict_marker_ranges(merged, MarkerSize::default());

    assert_eq!(ranges.len(), 2);
    match &ranges[0] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(slice_range(merged, range), "before\n");
        }
        other => panic!("expected leading text segment, got {other:?}"),
    }
    match &ranges[1] {
        ParsedConflictSegmentRanges::Text(range) => {
            assert_eq!(
                slice_range(merged, range),
                "<<<<<<< ours\nours\n||||||| base\nbase\n=======\ntheirs\n"
            );
        }
        other => panic!("expected malformed diff3 block to remain text, got {other:?}"),
    }
}

#[test]
fn conflicts_are_read_with_and_without_a_base() {
    let text = "\
header
<<<<<<< ours
two-way ours
=======
two-way theirs
>>>>>>> theirs
middle
<<<<<<< ours
three-way ours 1
three-way ours 2
||||||| base
three-way base
=======
three-way theirs
>>>>>>> theirs
footer
";
    assert_eq!(
        conflicts_in(text),
        [
            (None, "two-way ours\n", "two-way theirs\n"),
            (
                Some("three-way base\n"),
                "three-way ours 1\nthree-way ours 2\n",
                "three-way theirs\n"
            ),
        ]
    );
}

#[test]
fn every_part_of_a_conflict_can_be_empty() {
    for (text, conflict) in [
        (
            "before\n<<<<<<< ours\n=======\n>>>>>>> theirs\nafter\n",
            (None, "", ""),
        ),
        (
            "<<<<<<< ours\n=======\ntheirs\n>>>>>>> theirs\n",
            (None, "", "theirs\n"),
        ),
        (
            "<<<<<<< ours\nours\n=======\n>>>>>>> theirs\n",
            (None, "ours\n", ""),
        ),
        (
            "<<<<<<< ours\nours\n||||||| base\n=======\ntheirs\n>>>>>>> theirs\n",
            (Some(""), "ours\n", "theirs\n"),
        ),
    ] {
        assert_eq!(conflicts_in(text), [conflict], "{text}");
    }
}

#[test]
fn a_marker_can_carry_any_label_and_end_the_file() {
    let text = "\
<<<<<<< HEAD (feature/my-branch)
ours
||||||| merged common ancestors
base
======= some extra text
theirs
>>>>>>> origin/main (remote tracking)";
    assert_eq!(conflicts_in(text), [(Some("base\n"), "ours\n", "theirs\n")]);
}

#[test]
fn an_opener_inside_a_conflict_is_text_of_its_side() {
    let text = "<<<<<<< ours\n<<<<<<< nested\nours\n=======\ntheirs\n>>>>>>> theirs\n";
    assert_eq!(
        conflicts_in(text),
        [(None, "<<<<<<< nested\nours\n", "theirs\n")]
    );
}

#[test]
fn an_incomplete_conflict_stays_text() {
    for text in [
        "before\n=======\nafter\n",
        "before\n>>>>>>> theirs\nafter\n",
        "before\n<<<<<<< ours\nours 1\nours 2\n",
        "before\n<<<<<<< ours\nours\n=======\ntheirs\n",
        "before\n<<<<<<< ours\nours\n||||||| base\nbase\n",
        "before\n<<<<<<< ours\nours\n||||||| base\nbase\n=======\ntheirs\n",
    ] {
        let read: String = parse_conflict_marker_ranges(text, MarkerSize::default())
            .into_iter()
            .map(|segment| match segment {
                ParsedConflictSegmentRanges::Text(range) => slice_range(text, &range),
                ParsedConflictSegmentRanges::Conflict(_) => panic!("a conflict in {text}"),
            })
            .collect();
        assert_eq!(read, text);
    }

    let text = "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n<<<<<<< ours\nopen\n";
    assert_eq!(conflicts_in(text), [(None, "ours\n", "theirs\n")]);
}

// -- Rules that need no decision --

#[test]
fn a_change_of_one_side_or_the_same_of_both_is_safe_to_take() {
    use AutosolvePickSide::{Ours, Theirs};
    use AutosolveRule::{IdenticalSides, OnlyOursChanged, OnlyTheirsChanged};
    let base = Some("base\n");
    for (base, ours, theirs, picked) in [
        (base, "same\n", "same\n", Some((IdenticalSides, Ours))),
        (None, "same\n", "same\n", Some((IdenticalSides, Ours))),
        (base, "ours\n", "base\n", Some((OnlyOursChanged, Ours))),
        (
            base,
            "base\n",
            "theirs\n",
            Some((OnlyTheirsChanged, Theirs)),
        ),
        (base, "ours\n", "theirs\n", None),
        (None, "ours\n", "theirs\n", None),
    ] {
        assert_eq!(
            safe_auto_resolve_pick(base, ours, theirs, false),
            picked,
            "{base:?} {ours:?} {theirs:?}"
        );
    }
}

#[test]
fn a_difference_in_whitespace_is_taken_only_when_asked() {
    for base in [Some("base\n"), None] {
        let pick = |whitespace| {
            safe_auto_resolve_pick(base, "let  x = 1;\n", "let x  =  1;\n", whitespace)
        };
        assert_eq!(pick(false), None);
        assert_eq!(
            pick(true),
            Some((AutosolveRule::WhitespaceOnly, AutosolvePickSide::Ours))
        );
    }
}

#[test]
fn whitespace_only_diff_removes_whitespace_instead_of_collapsing_runs() {
    assert!(is_whitespace_only_diff("foo( 1 );", "foo(1) ;"));
    assert!(!is_whitespace_only_diff("foo(1);", "foo(2);"));
    assert!(!is_whitespace_only_diff("foo(1);", "foo(1);"));
}

// -- Line by line --

#[test]
fn subchunk_split_identical_sides_returns_none() {
    // Pass 1 handles this — don't split.
    assert!(split_conflict_into_subchunks("base\n", "same\n", "same\n").is_none());
}

#[test]
fn subchunk_split_ours_equals_base_returns_none() {
    // Pass 1 handles this.
    assert!(split_conflict_into_subchunks("base\n", "base\n", "changed\n").is_none());
}

#[test]
fn subchunk_split_theirs_equals_base_returns_none() {
    // Pass 1 handles this.
    assert!(split_conflict_into_subchunks("base\n", "changed\n", "base\n").is_none());
}

#[test]
fn subchunk_split_single_line_conflict_returns_none() {
    // Both sides changed the only line — no way to split meaningfully.
    assert!(split_conflict_into_subchunks("original\n", "ours\n", "theirs\n").is_none());
}

#[test]
fn subchunk_split_mixed_lines() {
    // Base has 3 lines. Ours changes line 1, theirs changes line 3.
    // Line 2 is the same across all three → context.
    let base = "aaa\nbbb\nccc\n";
    let ours = "AAA\nbbb\nccc\n";
    let theirs = "aaa\nbbb\nCCC\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs);
    assert!(subchunks.is_some(), "should split into subchunks");
    let subchunks = subchunks.unwrap();

    // All subchunks should be resolved because changes don't overlap.
    assert!(
        subchunks.iter().all(|c| matches!(c, Subchunk::Resolved(_))),
        "non-overlapping changes should all auto-merge"
    );

    // Concatenated resolved text should be the merged result.
    let merged: String = subchunks
        .iter()
        .map(|c| match c {
            Subchunk::Resolved(t) => t.as_str(),
            _ => panic!("unexpected conflict"),
        })
        .collect();
    assert_eq!(merged, "AAA\nbbb\nCCC\n");
}

#[test]
fn subchunk_split_with_remaining_conflict() {
    // Both sides change the same line (line 2), different changes on line 1.
    let base = "aaa\nbbb\nccc\n";
    let ours = "AAA\nBBB\nccc\n";
    let theirs = "XXX\nYYY\nccc\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs);
    assert!(subchunks.is_some(), "should split");
    let subchunks = subchunks.unwrap();

    let has_resolved = subchunks.iter().any(|c| matches!(c, Subchunk::Resolved(_)));
    let has_conflict = subchunks
        .iter()
        .any(|c| matches!(c, Subchunk::Conflict { .. }));
    assert!(has_resolved, "should have resolved parts (line 3)");
    assert!(has_conflict, "should have conflicting parts (lines 1-2)");
}

#[test]
fn subchunk_split_only_one_side_adds_lines() {
    // Ours adds a line, theirs doesn't change anything.
    // But theirs != base overall, so this is a genuine 3-way conflict.
    let base = "aaa\nccc\n";
    let ours = "aaa\nbbb\nccc\n";
    let theirs = "aaa\nCCC\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs);
    assert!(subchunks.is_some());
    let subchunks = subchunks.unwrap();

    // Should have context "aaa\n" resolved, then a conflict for the rest.
    let first = &subchunks[0];
    assert!(
        matches!(first, Subchunk::Resolved(t) if t == "aaa\n"),
        "first subchunk should be resolved context"
    );
}

#[test]
fn subchunk_split_both_change_same_line_identically() {
    // Both sides change line 2 the same way.
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nBBB\nccc\n";
    let theirs = "aaa\nBBB\nccc\n";

    // This would be caught by Pass 1 (ours == theirs), returns None.
    assert!(split_conflict_into_subchunks(base, ours, theirs).is_none());
}

#[test]
fn subchunk_split_nonoverlapping_changes_fully_merge() {
    // Ours changes line 1, theirs changes line 3. Line 2 is context.
    let base = "line1\nline2\nline3\n";
    let ours = "LINE1\nline2\nline3\n";
    let theirs = "line1\nline2\nLINE3\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs).unwrap();

    // Should be fully resolved.
    assert!(subchunks.iter().all(|c| matches!(c, Subchunk::Resolved(_))));

    let merged: String = subchunks
        .iter()
        .map(|c| match c {
            Subchunk::Resolved(t) => t.as_str(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(merged, "LINE1\nline2\nLINE3\n");
}

#[test]
fn subchunk_split_overlapping_different_changes_conflict() {
    // Both sides change the same line differently.
    let base = "ctx\noriginal\nctx2\n";
    let ours = "ctx\nours_version\nctx2\n";
    let theirs = "ctx\ntheirs_version\nctx2\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs).unwrap();

    // Should have context + conflict + context.
    assert_eq!(subchunks.len(), 3);
    assert!(matches!(&subchunks[0], Subchunk::Resolved(t) if t == "ctx\n"));
    assert!(
        matches!(&subchunks[1], Subchunk::Conflict { base, ours, theirs }
            if base == "original\n" && ours == "ours_version\n" && theirs == "theirs_version\n"
        )
    );
    assert!(matches!(&subchunks[2], Subchunk::Resolved(t) if t == "ctx2\n"));
}

#[test]
fn subchunk_split_empty_base() {
    // Empty base, both sides have content.
    let base = "";
    let ours = "aaa\n";
    let theirs = "bbb\n";

    // Both sides differ from base and from each other.
    let result = split_conflict_into_subchunks(base, ours, theirs);
    // Can't meaningfully split an empty base with different insertions.
    assert!(result.is_none());
}

#[test]
fn subchunk_split_with_deletions() {
    // Ours deletes line 2, theirs changes line 3.
    let base = "aaa\nbbb\nccc\n";
    let ours = "aaa\nccc\n";
    let theirs = "aaa\nbbb\nCCC\n";

    let subchunks = split_conflict_into_subchunks(base, ours, theirs);
    assert!(subchunks.is_some());
    let subchunks = subchunks.unwrap();

    // Should be fully resolved: non-overlapping changes.
    assert!(subchunks.iter().all(|c| matches!(c, Subchunk::Resolved(_))));

    let merged: String = subchunks
        .iter()
        .map(|c| match c {
            Subchunk::Resolved(t) => t.as_str(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(merged, "aaa\nCCC\n");
}

#[test]
fn subchunk_split_skips_large_inputs() {
    // Inputs exceeding SUBCHUNK_MAX_LINES (500) should return None.
    let large = (0..501).map(|i| format!("line {i}\n")).collect::<String>();
    let base = &large;
    let ours = &large.replace("line 0", "LINE 0");
    let theirs = &large.replace("line 1", "LINE 1");

    let result = split_conflict_into_subchunks(base, ours, theirs);
    assert!(
        result.is_none(),
        "inputs exceeding SUBCHUNK_MAX_LINES should return None"
    );

    // Just under the limit should still work.
    let medium = (0..500).map(|i| format!("line {i}\n")).collect::<String>();
    let base = &medium;
    let ours = &medium.replace("line 0", "LINE 0");
    let theirs = &medium.replace("line 1", "LINE 1");

    let result = split_conflict_into_subchunks(base, ours, theirs);
    assert!(
        result.is_some(),
        "inputs at SUBCHUNK_MAX_LINES boundary should still split"
    );
}

#[test]
fn subchunk_split_preserves_crlf_per_line_merge() {
    // CRLF content going through per_line_merge must preserve \r\n endings.
    let base = "aaa\r\nbbb\r\nccc\r\n";
    let ours = "aaa\r\nBBB\r\nccc\r\n";
    let theirs = "AAA\r\nbbb\r\nccc\r\n";
    let subchunks = split_conflict_into_subchunks(base, ours, theirs).unwrap();

    // Both changes are non-overlapping: ours changed line 2, theirs changed line 1.
    // Should fully resolve.
    assert!(
        subchunks.iter().all(|c| matches!(c, Subchunk::Resolved(_))),
        "expected all resolved subchunks, got: {subchunks:?}"
    );

    let merged: String = subchunks
        .iter()
        .map(|c| match c {
            Subchunk::Resolved(t) => t.as_str(),
            _ => unreachable!(),
        })
        .collect();

    // The reconstructed text must preserve CRLF endings.
    assert_eq!(merged, "AAA\r\nBBB\r\nccc\r\n");
    assert!(
        !merged.contains("\r\n") || merged.matches("\r\n").count() == merged.matches('\n').count(),
        "line endings should be consistently CRLF"
    );
}

#[test]
fn subchunk_split_preserves_crlf_diff_based_merge() {
    // CRLF content with different line counts goes through merge_line_hunks.
    let base = "aaa\r\nbbb\r\nccc\r\n";
    let ours = "aaa\r\nBBB\r\nXXX\r\nccc\r\n"; // inserted line
    let theirs = "AAA\r\nbbb\r\nccc\r\n"; // changed first line
    let subchunks = split_conflict_into_subchunks(base, ours, theirs);

    // Should produce some resolved content.
    assert!(
        subchunks.is_some(),
        "expected subchunks from diff-based merge"
    );
    let subchunks = subchunks.unwrap();

    // Collect all text from resolved subchunks.
    for chunk in &subchunks {
        match chunk {
            Subchunk::Resolved(text) => {
                // Every line in resolved subchunks must end with \r\n.
                for line in text.split_inclusive('\n') {
                    if !line.is_empty() {
                        assert!(
                            line.ends_with("\r\n"),
                            "resolved line should end with CRLF, got: {line:?}"
                        );
                    }
                }
            }
            Subchunk::Conflict { base, ours, theirs } => {
                // Conflict subchunk content should also preserve CRLF.
                for (label, text) in [("base", base), ("ours", ours), ("theirs", theirs)] {
                    for line in text.split_inclusive('\n') {
                        if !line.is_empty() {
                            assert!(
                                line.ends_with("\r\n"),
                                "{label} conflict line should end with CRLF, got: {line:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn detect_subchunk_line_ending_crlf_dominant() {
    assert_eq!(
        detect_line_ending_from_texts(
            ["a\r\nb\r\n", "c\r\n"],
            LineEndingDetectionMode::DominantCrlfVsLf
        ),
        "\r\n"
    );
}

#[test]
fn detect_subchunk_line_ending_lf_dominant() {
    assert_eq!(
        detect_line_ending_from_texts(["a\nb\n", "c\n"], LineEndingDetectionMode::DominantCrlfVsLf),
        "\n"
    );
}

#[test]
fn detect_subchunk_line_ending_mixed_prefers_majority() {
    // 2 CRLF vs 1 LF → CRLF wins.
    assert_eq!(
        detect_line_ending_from_texts(["a\r\nb\r\nc\n"], LineEndingDetectionMode::DominantCrlfVsLf),
        "\r\n"
    );
    // 1 CRLF vs 2 LF → LF wins.
    assert_eq!(
        detect_line_ending_from_texts(["a\r\nb\nc\n"], LineEndingDetectionMode::DominantCrlfVsLf),
        "\n"
    );
}

#[test]
fn detect_subchunk_line_ending_empty_defaults_to_lf() {
    assert_eq!(
        detect_line_ending_from_texts([""], LineEndingDetectionMode::DominantCrlfVsLf),
        "\n"
    );
    assert_eq!(
        detect_line_ending_from_texts([], LineEndingDetectionMode::DominantCrlfVsLf),
        "\n"
    );
}

// -- Whole plans --

/// The merged text, when every conflict can be resolved without a decision.
fn autosolved(base: Option<&str>, ours: &str, theirs: &str) -> Option<String> {
    let options = MergeOptions::default();
    let plan = build_merge_plan_with_optional_base(base, ours, theirs, &options);
    try_autosolve_merge_plan(&plan, &options)
}

#[test]
fn a_plan_is_resolved_only_when_no_conflict_is_left() {
    for newline in ["\n", "\r\n"] {
        let text = |lines: &str| lines.replace(' ', newline) + newline;
        let solved = |base: &str, ours: &str, theirs: &str| {
            autosolved(Some(&text(base)), &text(ours), &text(theirs))
        };
        // Changes in lines beside each other.
        assert_eq!(
            solved("top a b end", "top a B end", "top A b end"),
            Some(text("top A B end"))
        );
        // One line is changed by both sides.
        assert_eq!(solved("top a end", "top b end", "top c end"), None);
        // The first conflict could be resolved, the second one not.
        assert_eq!(
            solved("top a mid x end", "top b mid y end", "top b mid z end"),
            None
        );
        assert_eq!(
            solved("top a mid x end", "top b mid y end", "top b mid x end"),
            Some(text("top b mid y end"))
        );
    }
    assert_eq!(autosolved(None, "same\n", "same\n"), Some("same\n".into()));
    assert_eq!(autosolved(None, "ours\n", "theirs\n"), None);
}

/// Taking the local side is right only when the base has the same text too.
#[test]
fn a_plan_decides_what_is_a_change_in_whitespace_only() {
    let [ours, theirs] = ["foo( 1 );\r\n", "foo(1) ;\r\n"];
    assert!(is_whitespace_only_diff(ours, theirs));
    assert_eq!(
        autosolved(Some("foo(1);\r\n"), ours, theirs).as_deref(),
        Some(ours)
    );
    assert_eq!(autosolved(Some("bar();\r\n"), ours, theirs), None);
}

/// `mergetool --auto --marker-size 5` must not report the conflict resolved
/// just because its markers are shorter than the parser's default.
#[test]
fn plan_autosolve_with_a_short_marker_size_does_not_pass_markers_off_as_resolved() {
    let options = MergeOptions {
        marker_size: 5,
        ..MergeOptions::default()
    };
    let plan = build_merge_plan_with_optional_base(Some("base\n"), "ours\n", "theirs\n", &options);
    assert_eq!(
        try_autosolve_merge_plan(&plan, &options),
        None,
        "a real conflict was reported as auto-resolved"
    );
}

/// One side repeated a line beside a line that the other side changed. That
/// base line belongs to the change, so it says nothing about the conflict.
#[test]
fn a_line_repeated_beside_a_change_is_not_resolved_away() {
    for (base, ours, theirs) in [
        // Compared with `a`, only the remote side looks changed.
        ("a\nb\n", "a\na\nb\n", "b\nx\nb\n"),
        // Compared with `a` and `b`, both sides look like removals.
        ("a\nb\n", "a\na\n", "x\nb\nb\n"),
    ] {
        assert_eq!(autosolved(Some(base), ours, theirs), None, "{ours:?}");
    }
}

// -- Sessions --

#[test]
fn only_a_conflict_between_texts_has_a_plan() {
    use ConflictPayload::Absent;
    use ConflictResolverStrategy::*;
    let text = || ConflictPayload::Text("text\n".into());
    let binary = || ConflictPayload::Binary(vec![0xFF].into());
    for (kind, base, ours, theirs, strategy) in [
        (
            FileConflictKind::BothModified,
            text(),
            text(),
            text(),
            FullTextResolver,
        ),
        (
            FileConflictKind::BothModified,
            binary(),
            text(),
            text(),
            BinarySidePick,
        ),
        (
            FileConflictKind::DeletedByUs,
            text(),
            Absent,
            text(),
            TwoWayKeepDelete,
        ),
        (
            FileConflictKind::BothDeleted,
            text(),
            Absent,
            Absent,
            DecisionOnly,
        ),
    ] {
        let path = PathBuf::from("file");
        let session = ConflictSession::from_stage_inputs(path, kind, base, ours, theirs);
        assert_eq!(session.strategy, strategy, "{kind:?}");
        assert_eq!(
            session.merge_plan.is_some(),
            strategy == FullTextResolver,
            "{kind:?}"
        );
    }
}

#[test]
fn a_session_keeps_the_text_of_the_worktree_beside_its_plan() {
    let with_current = |current| {
        let text = |line: &str| ConflictPayload::Text(format!("before\n{line}\nafter\n").into());
        ConflictSession::from_stage_inputs_with_current(
            PathBuf::from("file.txt"),
            FileConflictKind::BothModified,
            text("base"),
            text("ours"),
            text("theirs"),
            current,
        )
    };
    let merged = "before\nmerged by hand\nafter\n";
    let session = with_current(Some(ConflictPayload::Text(merged.into())));
    assert_eq!(session.current_text(), Some(merged));
    let plan = session.merge_plan.expect("a merge plan");
    assert_eq!(plan.unresolved_block_indices().len(), 1);

    // A deleted file is known to be deleted, an unread one is not known.
    let deleted = with_current(Some(ConflictPayload::Absent));
    assert!(matches!(deleted.current, Some(ConflictPayload::Absent)));
    assert_eq!(deleted.current_text(), None);
    assert!(deleted.is_left_unmerged);
    let unread = with_current(None);
    assert!(unread.current.is_none());
    assert!(!unread.is_left_unmerged);
}

#[test]
fn a_version_is_chosen_for_a_file_with_nothing_of_a_merge_too_long_to_compare() {
    let mut session = text_session("base\n", "ours\n", "theirs\n");
    assert_eq!(
        session.clone().left_unmerged().strategy,
        ConflictResolverStrategy::FullTextResolver
    );
    session.merge_plan = None;
    let session = session.left_unmerged();
    assert!(session.is_left_unmerged);
    assert_eq!(session.strategy, ConflictResolverStrategy::BinarySidePick);
}

#[test]
fn a_merge_past_the_budget_has_no_plan() {
    let session = text_session("same\nbase\n", "same\nours\n", "same\ntheirs\n");
    let plan =
        |max_total_lines| session.plan_within(InteractiveMergePlanBudget { max_total_lines });
    assert!(plan(6).is_some());
    assert!(plan(5).is_none());
}

#[test]
fn git_leaves_ours_in_a_file_whose_lines_it_does_not_merge() {
    let on_disk = |text: Option<&str>| {
        let mut session = text_session("a\nbase\nz\n", "a\nours\nz\n", "a\ntheirs\nz\n");
        session.current = text.map(|text| ConflictPayload::Text(text.into()));
        assert!(!session.is_left_unmerged, "Git merges other files");
        session
    };
    // Git can check it out with other line endings than it has in the stage.
    for (text, expected) in [
        (Some("a\nours\nz\n"), true),
        (Some("a\r\nours\r\nz\r\n"), true),
        (Some("a\nours\nz\n\n"), false),
        (Some("a\ntheirs\nz\n"), false),
        (Some(""), false),
        (None, false),
    ] {
        let session = on_disk(text).without_line_merge();
        assert_eq!(session.is_left_unmerged, expected, "{text:?}");
        assert_eq!(session.strategy, ConflictResolverStrategy::FullTextResolver);
    }

    // Without a plan nobody would see that theirs is missing.
    for (text, strategy) in [
        ("a\nours\nz\n", ConflictResolverStrategy::BinarySidePick),
        ("by hand\n", ConflictResolverStrategy::FullTextResolver),
    ] {
        let mut too_long = on_disk(Some(text));
        too_long.merge_plan = None;
        assert_eq!(too_long.without_line_merge().strategy, strategy);
    }
}

#[test]
fn a_file_that_one_side_deleted_is_not_left_as_ours() {
    let text = || ConflictPayload::Text("a\n".into());
    let session = ConflictSession::from_stage_inputs_with_current(
        PathBuf::from("file.txt"),
        FileConflictKind::DeletedByThem,
        text(),
        text(),
        ConflictPayload::Absent,
        Some(text()),
    );
    let session = session.without_line_merge();
    assert!(!session.is_left_unmerged);
    assert_eq!(session.strategy, ConflictResolverStrategy::TwoWayKeepDelete);
}

/// Text of a merge can look like a marker, such as an underlined heading or an
/// example in a document about merge conflicts.
#[test]
fn markers_are_longer_than_text_that_looks_like_one() {
    let example = "<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> branch\n";
    for (common, base, ours, theirs) in [
        (
            "Title\n\n",
            "intro\nline2\n",
            "Heading\n=======\n",
            "Other\n-------\n",
        ),
        ("doc\n<<<<<<< example\n", "base\n", "ours\n", "theirs\n"),
        (example, "base\n", "ours\n", "theirs\n"),
    ] {
        let text = |change: &str| format!("{common}{change}\nend\n");
        let session = text_session(&text(base), &text(ours), &text(theirs));
        let options = MergeOptions {
            style: ConflictStyle::Diff3,
            marker_size: session.collision_free_marker_size(),
            ..MergeOptions::default()
        };
        let plan = session.merge_plan.as_ref().expect("a merge plan");
        let merged = render_merge_plan(plan, &options).output;
        assert_eq!(
            conflicts_in(&merged),
            [(Some(base), ours, theirs)],
            "{merged}"
        );
    }
}

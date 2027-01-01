use super::{StashDiff, StashLines, StashSplitError};
use crate::domain::{DiffArea, DiffTarget};
use crate::patch_action::{DiffActionSnapshot, SourceLineSelection, parse_exact_diff};

fn snapshot(area: DiffArea, old: &str, new: &str, changes: &str) -> DiffActionSnapshot {
    let patch = format!("diff --git a/file b/file\n--- a/file\n+++ b/file\n{changes}");
    DiffActionSnapshot {
        diff: parse_exact_diff(
            DiffTarget::working_tree("file".into(), area),
            patch.into_bytes(),
        )
        .unwrap(),
        old: old.into(),
        new: new.into(),
        policy: [].into(),
    }
}

fn lines(old: &[u32], new: &[u32]) -> SourceLineSelection {
    SourceLineSelection {
        old: old.iter().copied().collect(),
        new: new.iter().copied().collect(),
    }
}

#[test]
fn splits_neighbouring_replacements_and_projects_worktree_offsets_on_both_sides() {
    let index = "A\nB\nextra\nc\nd\n";
    let diff = StashDiff {
        staged: Some(snapshot(
            DiffArea::Staged,
            "a\nb\nc\nd\n",
            index,
            "@@ -1,4 +1,5 @@\n-a\n-b\n+A\n+B\n+extra\n c\n d\n",
        )),
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            index,
            "A\nB\nextra\nC\nD\n",
            "@@ -1,5 +1,5 @@\n A\n B\n extra\n-c\n-d\n+C\n+D\n",
        )),
    };
    let split = diff
        .partition(&StashLines {
            staged: lines(&[1], &[1, 3]),
            unstaged: lines(&[5], &[5]),
        })
        .unwrap();
    assert_eq!(split.saved.index.as_deref(), Some("A\nb\nextra\nc\nd\n"));
    assert_eq!(split.saved.worktree.as_deref(), Some("A\nb\nextra\nc\nD\n"));
    assert_eq!(split.remaining.index.as_deref(), Some("a\nB\nc\nd\n"));
    assert_eq!(split.remaining.worktree.as_deref(), Some("a\nB\nC\nd\n"));
}

#[test]
fn adjacent_staged_and_unstaged_replacements_keep_their_order_on_either_side() {
    let diff = StashDiff {
        staged: Some(snapshot(
            DiffArea::Staged,
            "a\nb\nc\n",
            "a\nB\nc\n",
            "@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n",
        )),
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "a\nB\nc\n",
            "A\nB\nC\n",
            "@@ -1,3 +1,3 @@\n-a\n+A\n B\n-c\n+C\n",
        )),
    };
    let split = diff
        .partition(&StashLines {
            staged: lines(&[2], &[2]),
            unstaged: lines(&[3], &[3]),
        })
        .unwrap();
    assert_eq!(split.saved.index.as_deref(), Some("a\nB\nc\n"));
    assert_eq!(split.saved.worktree.as_deref(), Some("a\nB\nC\n"));
    assert_eq!(split.remaining.index.as_deref(), Some("a\nb\nc\n"));
    assert_eq!(split.remaining.worktree.as_deref(), Some("A\nb\nc\n"));
    let inverse = diff
        .partition(&StashLines {
            unstaged: lines(&[1], &[1]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(inverse.saved, split.remaining);
    assert_eq!(inverse.remaining, split.saved);
}

#[test]
fn an_unstaged_removal_of_a_staged_addition_must_follow_that_addition() {
    let diff = StashDiff {
        staged: Some(snapshot(
            DiffArea::Staged,
            "a\n",
            "a\nb\n",
            "@@ -1 +1,2 @@\n a\n+b\n",
        )),
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "a\nb\n",
            "a\nc\nd\n",
            "@@ -1,2 +1,3 @@\n a\n-b\n+c\n+d\n",
        )),
    };
    let mut selected = StashLines {
        staged: lines(&[], &[2]),
        ..Default::default()
    };
    assert!(matches!(
        diff.partition(&selected),
        Err(StashSplitError::Overlap(2))
    ));
    selected.unstaged = lines(&[2], &[2]);
    let split = diff.partition(&selected).unwrap();
    assert_eq!(split.saved.index.as_deref(), Some("a\nb\n"));
    assert_eq!(split.saved.worktree.as_deref(), Some("a\nc\n"));
    assert_eq!(split.remaining.worktree.as_deref(), Some("a\nd\n"));
}

#[test]
fn reinstating_a_staged_deletion_does_not_duplicate_the_line() {
    let diff = StashDiff {
        staged: Some(snapshot(
            DiffArea::Staged,
            "a\nb\nc\n",
            "a\nc\n",
            "@@ -1,3 +1,2 @@\n a\n-b\n c\n",
        )),
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "a\nc\n",
            "a\nb\nextra\nc\n",
            "@@ -1,2 +1,4 @@\n a\n+b\n+extra\n c\n",
        )),
    };
    let mut selected = StashLines {
        staged: lines(&[2], &[]),
        ..Default::default()
    };
    assert_eq!(
        diff.partition(&selected),
        Err(StashSplitError::Reintroduced { old: 2, new: 2 })
    );
    selected.unstaged = lines(&[], &[2]);
    let split = diff.partition(&selected).unwrap();
    assert_eq!(split.saved.index.as_deref(), Some("a\nc\n"));
    assert_eq!(split.saved.worktree.as_deref(), Some("a\nb\nc\n"));
    assert_eq!(split.remaining.index.as_deref(), Some("a\nb\nc\n"));
    assert_eq!(
        split.remaining.worktree.as_deref(),
        Some("a\nb\nextra\nc\n")
    );
}

#[test]
fn undoing_a_staged_replacement_cannot_add_a_duplicate_original_line() {
    let diff = StashDiff {
        staged: Some(snapshot(
            DiffArea::Staged,
            "old\n",
            "replacement\n",
            "@@ -1 +1 @@\n-old\n+replacement\n",
        )),
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "replacement\n",
            "old\nextra\n",
            "@@ -1 +1,2 @@\n-replacement\n+old\n+extra\n",
        )),
    };
    let mut selected = StashLines {
        unstaged: lines(&[], &[1]),
        ..Default::default()
    };
    assert_eq!(
        diff.partition(&selected),
        Err(StashSplitError::Reintroduced { old: 1, new: 1 })
    );
    selected.staged = lines(&[1], &[1]);
    selected.unstaged.old.insert(1);
    let split = diff.partition(&selected).unwrap();
    assert_eq!(split.saved.index.as_deref(), Some("replacement\n"));
    assert_eq!(split.saved.worktree.as_deref(), Some("old\n"));
    assert_eq!(split.remaining.index.as_deref(), Some("old\n"));
    assert_eq!(split.remaining.worktree.as_deref(), Some("old\nextra\n"));
}

#[test]
fn removing_the_newline_alone_is_rejected_if_it_would_join_two_lines() {
    let diff = StashDiff {
        staged: None,
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "a",
            "a\nb\n",
            "@@ -1 +1,2 @@\n-a\n\\ No newline at end of file\n+a\n+b\n",
        )),
    };
    let selected = StashLines {
        unstaged: lines(&[], &[2]),
        ..Default::default()
    };
    assert_eq!(
        diff.partition(&selected),
        Err(StashSplitError::FinalNewline)
    );
}

#[test]
fn splits_single_added_line_and_removal_without_changing_line_endings() {
    let diff = StashDiff {
        staged: None,
        unstaged: Some(snapshot(
            DiffArea::Unstaged,
            "a\r\nb\r\ntail",
            "A\r\nB\r\ntail",
            "@@ -1,3 +1,3 @@\n-a\r\n-b\r\n+A\r\n+B\r\n tail\n\\ No newline at end of file\n",
        )),
    };
    let split = diff
        .partition(&StashLines {
            unstaged: lines(&[2], &[1]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(split.saved.worktree.as_deref(), Some("a\r\nA\r\ntail"));
    assert_eq!(split.remaining.worktree.as_deref(), Some("b\r\nB\r\ntail"));
}

use super::build_file_diff_plan_from_patch;
use crate::domain::{Diff, DiffArea, DiffTarget};
use crate::file_diff::{FileDiffEofNewline, FileDiffPlan, FileDiffPlanRun};
use crate::partial_patch::build_unified_patch_for_hunk;

fn diff(patch: &str) -> Diff {
    Diff::from_unified(
        DiffTarget::working_tree("file".into(), DiffArea::Unstaged),
        patch,
    )
}

fn plan(patch: &str, old: usize, new: usize) -> Option<FileDiffPlan> {
    build_file_diff_plan_from_patch(&diff(patch), old, new)
}

#[test]
fn git_extended_headers_do_not_hide_the_text_hunks() {
    for headers in [
        "old mode 100644\nnew mode 100755",
        "similarity index 50%\ncopy from a\ncopy to b",
        "dissimilarity index 99%",
    ] {
        let patch = format!(
            "diff --git a/a b/b\n{headers}\nindex 12345..67890\n--- a/a\n+++ b/b\n@@ -1 +1 @@\n-old\n+new\n"
        );
        assert!(plan(&patch, 1, 1).is_some(), "{headers}");
    }
}

#[test]
fn a_second_file_is_rejected_even_if_the_first_has_no_hunks() {
    for first in [
        "Binary files a/a and b/a differ",
        "similarity index 100%\nrename from a\nrename to b",
        "new file mode 100644\nindex 0000000..e69de29",
    ] {
        let patch = format!(
            "diff --git a/a b/a\n{first}\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-before\n+after\n"
        );
        assert!(plan(&patch, 1, 1).is_none(), "{first}");
    }
}

#[test]
fn mixed_hunks_pair_replacements_and_join_context_across_the_gap() {
    use FileDiffPlanRun::{Add, Context, Modify, Remove};
    let patch = "@@ -1,3 +1,4 @@\n A\n-B\n+b\n+c\n C\n@@ -6,2 +7 @@\n-F\n G\n";
    let result = plan(patch, 8, 8).unwrap();
    assert_eq!(
        result.runs,
        [
            Context {
                old_start: 0,
                new_start: 0,
                len: 1
            },
            Modify {
                old_start: 1,
                new_start: 1,
                len: 1
            },
            Add {
                new_start: 2,
                len: 1
            },
            Context {
                old_start: 2,
                new_start: 3,
                len: 3
            },
            Remove {
                old_start: 5,
                len: 1
            },
            Context {
                old_start: 6,
                new_start: 6,
                len: 2
            },
        ]
    );
    assert_eq!((result.row_count, result.inline_row_count), (9, 10));
}

#[test]
fn no_newline_markers_identify_the_side_and_consume_no_rows() {
    use FileDiffEofNewline::{MissingInNew, MissingInOld};
    for (body, expected) in [
        (
            "-same\n\\ No newline at end of file\n+same\n",
            Some(MissingInOld),
        ),
        (
            "-same\n+same\n\\ No newline at end of file\n",
            Some(MissingInNew),
        ),
        (
            "-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n",
            None,
        ),
    ] {
        let result = plan(&format!("@@ -1 +1 @@\n{body}"), 1, 1).unwrap();
        assert_eq!(result.eof_newline, expected);
        assert_eq!((result.row_count, result.inline_row_count), (1, 2));
    }
    let missing_both = "@@ -1,2 +1,2 @@\n-old\n+new\n tail\n\\ No newline at end of file\n";
    assert_eq!(plan(missing_both, 2, 2).unwrap().eof_newline, None);
}

#[test]
fn an_untrustworthy_patch_requires_a_source_comparison() {
    for patch in [
        "Binary files a and b differ\n",
        "@@ -1 +1 @@\n-old\n+new\n... diff truncated at the 3-line display limit\n",
        "@@ -1 +1 @@\n-old\n+new\n@@ -1 +1 @@\n-old\n+new\n",
        "@@ -1 +1 @@\n-old\n+new\n\\ No newline at end of file\n",
        "@@ -1 +1 @@\n-old\n+new\ndiff --git a/other b/other\n",
        "@@ -1 +1 @@\n-old\n",
        "@@ -1 +1 @@\n-old\n+new\n+extra\n",
        "@@@ -1 -2 +1 @@@\n--old\n++new\n",
    ] {
        assert!(plan(patch, 2, 2).is_none(), "{patch:?}");
    }
}

#[test]
fn selecting_a_hunk_after_coalescing_stages_only_its_original_git_range() {
    use crate::domain::DiffLineKind;
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = crate::test_support::git_fixture::git_command()
            .current_dir(dir.path())
            .args(["-c", "core.autocrlf=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    git(&["init", "-b", "main"]);
    let path = dir.path().join("file");
    let original = "A\nB\nC\nD\nE\nF\nG\nH\n";
    let edited = "A\nb\nC\nD\nE\nF\ng\nH\n";
    std::fs::write(&path, original).unwrap();
    git(&["add", "file"]);
    std::fs::write(&path, edited).unwrap();
    let raw = git(&[
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--inter-hunk-context=0",
        "-U1",
        "--",
        "file",
    ]);
    let patch = diff(std::str::from_utf8(&raw).unwrap());
    let result = build_file_diff_plan_from_patch(&patch, 8, 8).unwrap();
    assert_eq!(result.runs.len(), 5);
    let hunks: Vec<_> = patch
        .lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| (line.kind == DiffLineKind::Hunk).then_some(i))
        .collect();
    assert_eq!(hunks.len(), 2);
    let selected = build_unified_patch_for_hunk(&patch.lines, hunks[1]).unwrap();
    std::fs::write(dir.path().join("selected.patch"), selected).unwrap();
    git(&["apply", "--cached", "selected.patch"]);
    assert_eq!(git(&["show", ":file"]), b"A\nB\nC\nD\nE\nF\ng\nH\n");
    git(&["apply", "--cached", "--reverse", "selected.patch"]);
    assert_eq!(git(&["show", ":file"]), original.as_bytes());
    assert_eq!(std::fs::read_to_string(path).unwrap(), edited);
}

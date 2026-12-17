use super::*;
use crate::diff::annotate_unified;
use crate::domain::{Diff, DiffArea, DiffTarget};
use std::time::{Duration, Instant};

#[test]
fn reverse_line_patch_uses_the_quoted_rename_destination_on_both_sides() {
    let rows = annotate_unified(&Diff::from_unified(
        DiffTarget::working_tree("new\tname".into(), DiffArea::Staged),
        concat!(
            "diff --git a/old \"b/new\\tname\"\n",
            "similarity index 80%\nrename from old\nrename to \"new\\tname\"\n",
            "index abc1234..def5678 100644\n--- a/old\n+++ \"b/new\\tname\"\n",
            "@@ -1,2 +1,3 @@\n first\n+added\n last\n",
        ),
    ));
    let patch = build_unified_patch_for_selected_lines_across_hunks_for_reverse_apply(
        &rows,
        &[9].into_iter().collect(),
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(patch).unwrap(),
        concat!(
            "diff --git \"a/new\\tname\" \"b/new\\tname\"\n",
            "--- \"a/new\\tname\"\n+++ \"b/new\\tname\"\n",
            "@@ -1,2 +1,3 @@\n first\n+added\n last\n",
        )
    );
}

#[test]
fn large_created_file_block_prepares_exact_patch_in_both_directions() {
    let text = format!(
        "diff --git a/file.rs b/file.rs\n--- /dev/null\n+++ b/file.rs\n@@ -0,0 +1,199002 @@\n+fn f() {{\n{}+}}\n",
        "+a();\n".repeat(199_000)
    );
    let rows = annotate_unified(&Diff::from_unified(
        DiffTarget::working_tree("file.rs".into(), DiffArea::Unstaged),
        &text,
    ));
    let selected = (4..rows.len()).collect();
    let start = Instant::now();
    let forward = build_unified_patch_for_selected_lines_across_hunks(&rows, &selected).unwrap();
    let reverse =
        build_unified_patch_for_selected_lines_across_hunks_for_reverse_apply(&rows, &selected)
            .unwrap();
    assert_eq!(forward, text.as_bytes());
    assert_eq!(reverse, text.as_bytes());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "large block preparation exceeded five seconds"
    );
}

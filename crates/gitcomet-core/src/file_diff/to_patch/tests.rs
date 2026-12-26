use super::diff_texts;
use crate::domain::{Diff, DiffArea, DiffLineKind, DiffTarget};
use crate::file_diff::build_file_diff_plan_from_patch;

fn diff(old: &str, new: &str) -> Diff {
    let target = DiffTarget::working_tree("file".into(), DiffArea::Unstaged);
    diff_texts(target, old, new).expect("a small patch")
}

fn patch(old: &str, new: &str) -> String {
    let lines = diff(old, new).lines;
    lines
        .iter()
        .map(|line| format!("{}\n", line.text.as_ref()))
        .collect()
}

/// One of the texts a patch was made of, when it has all lines of both.
fn side(diff: &Diff, own: DiffLineKind) -> String {
    let mut text = String::new();
    let mut is_own = false;
    for line in &diff.lines {
        let raw = line.text.as_ref();
        if raw.starts_with('\\') {
            if is_own {
                text.pop();
            }
            continue;
        }
        is_own = line.kind == own || line.kind == DiffLineKind::Context;
        if is_own {
            text.push_str(&raw[1..]);
            text.push('\n');
        }
    }
    text
}

#[test]
fn a_patch_reads_like_one_that_git_wrote() {
    let line = |number: usize| format!("line {number}\n");
    let old: String = (1..=30).map(line).collect();
    let new = old
        .replace("line 5\n", "LINE 5\n")
        .replace("line 7\n", "line 7\nadded after 7\n")
        .replace("line 20\nline 21\n", "");

    // From `git diff --histogram`, without the text after the second @@.
    let expected = "@@ -2,9 +2,10 @@
 line 2
 line 3
 line 4
-line 5
+LINE 5
 line 6
 line 7
+added after 7
 line 8
 line 9
 line 10
@@ -17,8 +18,6 @@
 line 17
 line 18
 line 19
-line 20
-line 21
 line 22
 line 23
 line 24
@@ -27,4 +26,4 @@
 line 27
 line 28
 line 29
-line 30
\\ No newline at end of file
+line 30
";
    assert_eq!(patch(old.trim_end_matches('\n'), &new), expected);
}

#[test]
fn an_empty_text_has_no_lines_in_the_patch() {
    let text = "one\ntwo\n";
    assert_eq!(patch("", text), "@@ -0,0 +1,2 @@\n+one\n+two\n");
    assert_eq!(patch(text, ""), "@@ -1,2 +0,0 @@\n-one\n-two\n");
}

#[test]
fn a_patch_says_everything_that_differs() {
    // Every text of up to four lines that say one of two things, with and
    // without a newline at the end. The context reaches over all of it.
    let mut texts = vec![String::new()];
    for length in 1..=4 {
        for words in 0..1 << length {
            let lines = (0..length).map(|line| if words >> line & 1 == 0 { "a" } else { "b" });
            let text = lines.collect::<Vec<_>>().join("\n");
            texts.push(format!("{text}\n"));
            texts.push(text);
        }
    }
    for old in &texts {
        for new in &texts {
            let diff = diff(old, new);
            if old == new {
                assert!(diff.lines.is_empty(), "{old:?} has no changes");
                continue;
            }
            assert_eq!(side(&diff, DiffLineKind::Remove), *old, "{old:?} {new:?}");
            assert_eq!(side(&diff, DiffLineKind::Add), *new, "{old:?} {new:?}");
            let (old_lines, new_lines) = (old.lines().count(), new.lines().count());
            assert!(
                build_file_diff_plan_from_patch(&diff, old_lines, new_lines).is_some(),
                "{old:?} {new:?}: the rows of a diff can be made of it"
            );
        }
    }
}

#[test]
fn a_patch_that_is_too_long_to_show_is_left_out() {
    let target = DiffTarget::working_tree("file".into(), DiffArea::Unstaged);
    let long = "\n".repeat(Diff::MAX_UNIFIED_LINES);
    assert!(diff_texts(target, "", &long).is_none());
}

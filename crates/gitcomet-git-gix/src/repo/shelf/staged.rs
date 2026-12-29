//! Whether the version of a file in the working folder still has every change
//! that was staged for it.

use gitcomet_core::diff::parse_unified_hunk_header;
use std::ops::Range;

/// One hunk of a diff made with `-U0`, so every line in it is a change.
struct Hunk<'a> {
    old: Range<usize>,
    new: Range<usize>,
    removed: Vec<&'a [u8]>,
    added: Vec<&'a [u8]>,
}

#[derive(Default)]
struct Changes<'a> {
    hunks: Vec<Hunk<'a>>,
    binary: bool,
    mode: bool,
}

impl<'a> Changes<'a> {
    fn parse(diff: &'a [u8]) -> Self {
        let mut changes = Self::default();
        let mut in_hunk = false;
        for line in diff.split_inclusive(|byte| *byte == b'\n') {
            if line.starts_with(b"diff --git ") {
                in_hunk = false;
            } else if line.starts_with(b"@@ ") {
                let ranges = parse_unified_hunk_header(line).and_then(|header| {
                    let [old, new] = header.two_way()?;
                    Some((old.line_range()?, new.line_range()?))
                });
                in_hunk = ranges.is_some();
                changes.hunks.extend(ranges.map(|(old, new)| Hunk {
                    old,
                    new,
                    removed: Vec::new(),
                    added: Vec::new(),
                }));
            } else if in_hunk && let Some(hunk) = changes.hunks.last_mut() {
                match line.split_first() {
                    Some((b'-', text)) => hunk.removed.push(text),
                    Some((b'+', text)) => hunk.added.push(text),
                    _ => {}
                }
            } else {
                changes.binary |= line.starts_with(b"Binary files ");
                changes.mode |= line.starts_with(b"old mode ");
            }
        }
        changes
    }

    fn content(&self) -> bool {
        self.binary || !self.hunks.is_empty()
    }
}

/// Whether the folder's version lost a staged change: a staged line was
/// edited or removed again, or a line whose removal was staged came back.
/// `staged` is the diff from `HEAD` to the index and `unstaged` the one from
/// the index to the folder, both without context lines.
pub(super) fn staged_change_is_gone(staged: &[u8], unstaged: &[u8]) -> bool {
    let (staged, unstaged) = (Changes::parse(staged), Changes::parse(unstaged));
    if (staged.mode && unstaged.mode)
        || ((staged.binary || unstaged.binary) && staged.content() && unstaged.content())
    {
        return true;
    }
    staged.hunks.iter().any(|ours| {
        unstaged.hunks.iter().any(|later| {
            // Both name lines of the staged version.
            let touches = ours.new.start <= later.old.end && later.old.start <= ours.new.end;
            let edits = ours.new.start.max(later.old.start) < ours.new.end.min(later.old.end);
            edits
                || (touches
                    && !ours.removed.is_empty()
                    && later
                        .added
                        .windows(ours.removed.len())
                        .any(|lines| lines == ours.removed))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::staged_change_is_gone;

    fn gone(staged: &str, unstaged: &str) -> bool {
        staged_change_is_gone(staged.as_bytes(), unstaged.as_bytes())
    }

    #[test]
    fn a_staged_line_edited_or_removed_again_is_gone() {
        let staged = "@@ -2 +2 @@ one\n-two\n+TWO\n";
        assert!(gone(staged, "@@ -2 +2 @@ one\n-TWO\n+2\n"));
        assert!(gone(staged, "@@ -1,3 +0,0 @@\n-one\n-TWO\n-three\n"));
        assert!(gone("@@ -0,0 +1,2 @@\n+a\n+b\n", "@@ -2 +2 @@ a\n-b\n+c\n"));
    }

    #[test]
    fn edits_next_to_a_staged_line_keep_it() {
        let staged = "@@ -2 +2 @@ one\n-two\n+TWO\n";
        assert!(!gone(staged, "@@ -3 +3 @@ TWO\n-three\n+3\n"));
        assert!(!gone(staged, "@@ -1 +1 @@\n-one\n+1\n"));
        assert!(!gone(staged, "@@ -2,0 +3 @@ TWO\n+new\n"));
        // Between two staged lines.
        assert!(!gone(
            "@@ -0,0 +1,2 @@\n+a\n+b\n",
            "@@ -1,0 +2 @@ a\n+middle\n"
        ));
        assert!(!gone(staged, ""));
    }

    #[test]
    fn a_removed_line_put_back_undoes_the_staged_removal() {
        let staged = "@@ -2 +1,0 @@ one\n-two\n";
        assert!(gone(staged, "@@ -1,0 +2 @@ one\n+two\n"));
        assert!(gone(staged, "@@ -1 +1,3 @@\n-one\n+1\n+two\n+2.5\n"));
        assert!(!gone(staged, "@@ -1,0 +2 @@ one\n+other\n"));
        assert!(!gone(staged, "@@ -3,0 +4 @@ four\n+two\n"));
    }

    #[test]
    fn binary_and_mode_changes_cannot_be_combined() {
        let binary = "diff --git a/x b/x\nindex 1..2 100644\nBinary files a/x and b/x differ\n";
        let mode = "diff --git a/x b/x\nold mode 100644\nnew mode 100755\n";
        let text = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -9 +9 @@\n-a\n+b\n";
        assert!(gone(binary, binary));
        assert!(gone(binary, text) && gone(text, binary));
        assert!(gone(mode, mode));
        assert!(!gone(mode, text) && !gone(text, mode) && !gone(binary, mode));
    }

    /// Replacing a file with a link prints two sections for one path.
    #[test]
    fn sections_after_the_first_have_their_own_headers() {
        let retyped = concat!(
            "diff --git a/x b/x\ndeleted file mode 100644\n--- a/x\n+++ /dev/null\n",
            "@@ -1 +0,0 @@\n-text\n",
            "diff --git a/x b/x\nnew file mode 120000\n--- /dev/null\n+++ b/x\n",
            "@@ -0,0 +1 @@\n+target\n\\ No newline at end of file\n",
        );
        assert!(gone(
            retyped,
            "@@ -1 +1 @@\n-target\n\\ No newline at end of file\n+other\n"
        ));
        assert!(!gone(retyped, "diff --git a/x b/x\n"));
    }
}

//! Writes what differs between two texts as Git writes the patch of a file.

use crate::domain::{Diff, DiffTarget};
use gix_imara_diff::{Algorithm, Hunk, InternedInput, Token};
use std::ops::Range;

/// How many unchanged lines Git shows on each side of a change.
const CONTEXT: u32 = 3;

/// Lines of one text as the header of a hunk names them: Git counts from one,
/// and names the line before an empty range.
fn header_range(lines: &Range<u32>) -> String {
    let start = lines.start + u32::from(!lines.is_empty());
    format!("{start},{}", lines.len())
}

struct PatchWriter<'a> {
    input: &'a InternedInput<&'a str>,
    patch: String,
}

impl PatchWriter<'_> {
    /// Each line still ends as it does in its text.
    fn write_lines(&mut self, sign: char, lines: &[Token]) {
        for &line in lines {
            let line = self.input.interner[line];
            self.patch.push(sign);
            self.patch.push_str(line);
            if !line.ends_with('\n') {
                self.patch.push_str("\n\\ No newline at end of file\n");
            }
        }
    }

    /// Writes changes that share a hunk.
    fn write_hunk(&mut self, changes: &[Hunk]) {
        let (Some(first), Some(last)) = (changes.first(), changes.last()) else {
            return;
        };
        let (old, new) = (&self.input.before, &self.input.after);
        let before = first.before.start.min(CONTEXT);
        let after = (old.len() as u32 - last.before.end).min(CONTEXT);
        let old_range = header_range(&(first.before.start - before..last.before.end + after));
        let new_range = header_range(&(first.after.start - before..last.after.end + after));
        self.patch += &format!("@@ -{old_range} +{new_range} @@\n");

        let at = |lines: Range<u32>| lines.start as usize..lines.end as usize;
        let mut unchanged = first.before.start - before;
        for change in changes {
            self.write_lines(' ', &old[at(unchanged..change.before.start)]);
            self.write_lines('-', &old[at(change.before.clone())]);
            self.write_lines('+', &new[at(change.after.clone())]);
            unchanged = change.before.end;
        }
        self.write_lines(' ', &old[at(unchanged..unchanged + after)]);
    }
}

/// The hunks between two texts that Git has no patch of. `None` if they are
/// more than a [`Diff`] holds.
pub fn diff_texts(target: DiffTarget, old: &str, new: &str) -> Option<Diff> {
    let mut input = InternedInput::default();
    input.update_before(old.split_inclusive('\n'));
    input.update_after(new.split_inclusive('\n'));
    let mut diff = gix_imara_diff::Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    let changes: Vec<Hunk> = diff.hunks().collect();
    let mut writer = PatchWriter {
        input: &input,
        patch: String::new(),
    };
    // One hunk for changes that are so close that their context touches.
    let is_close = |one: &Hunk, next: &Hunk| next.before.start - one.before.end <= 2 * CONTEXT;
    for changes in changes.chunk_by(is_close) {
        writer.write_hunk(changes);
    }
    let patch = writer.patch;
    let lines = memchr::memchr_iter(b'\n', patch.as_bytes()).count();
    Diff::fits_unified_limits(patch.len() as u64, lines)
        .then(|| Diff::from_unified_owned(target, patch))
}

#[cfg(test)]
mod tests;

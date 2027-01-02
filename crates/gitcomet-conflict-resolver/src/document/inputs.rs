//! The texts a merge reads: base, local and remote.

use super::{MergeInput, MergeSide};
use memchr::{memchr, memchr_iter};
use std::ops::Range;
use std::sync::Arc;

/// One input and where its lines start.
#[derive(Clone, Debug)]
pub struct InputText {
    text: Arc<str>,
    line_starts: Arc<[usize]>,
    /// The ending every line has, or `None` when they are mixed.
    line_ending: Option<&'static str>,
}

impl InputText {
    pub fn new(text: Arc<str>) -> Self {
        let bytes = text.as_bytes();
        let line_starts: Arc<[usize]> = (!bytes.is_empty())
            .then_some(0)
            .into_iter()
            .chain(memchr_iter(b'\n', bytes).map(|newline| newline + 1))
            .filter(|&start| start < bytes.len())
            .collect();
        let line_ending = if memchr(b'\r', bytes).is_none() {
            Some("\n")
        } else {
            memchr_iter(b'\n', bytes)
                .all(|newline| newline > 0 && bytes[newline - 1] == b'\r')
                .then_some("\r\n")
        };
        Self {
            text,
            line_starts,
            line_ending,
        }
    }

    pub fn text(&self) -> &Arc<str> {
        &self.text
    }

    /// The lines that hold text. A final newline does not start another one.
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    fn line_start(&self, line: usize) -> usize {
        self.line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len())
    }

    /// Where `lines` are in the text, each with its ending.
    pub fn bytes(&self, lines: &Range<usize>) -> Range<usize> {
        let start = self.line_start(lines.start);
        start..self.line_start(lines.end).max(start)
    }

    /// The line that holds the byte at `offset`, or the last one.
    pub fn line_at(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    /// `lines` exactly as the input has them.
    pub fn slice(&self, lines: &Range<usize>) -> &str {
        &self.text[self.bytes(lines)]
    }

    /// Append `lines`, each ending in `line_ending`.
    pub(super) fn push_lines(&self, lines: &Range<usize>, line_ending: &str, out: &mut String) {
        let text = self.slice(lines);
        if text.is_empty() {
            return;
        }
        if self.line_ending == Some(line_ending) {
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push_str(line_ending);
            }
            return;
        }
        for line in text.lines() {
            out.push_str(line);
            out.push_str(line_ending);
        }
    }
}

/// The inputs of one merge.
#[derive(Clone, Debug)]
pub struct MergeInputs {
    base: Option<InputText>,
    local: InputText,
    remote: InputText,
    line_ending: &'static str,
}

impl PartialEq for MergeInputs {
    fn eq(&self, other: &Self) -> bool {
        let text = |input: &InputText| Arc::clone(input.text());
        self.line_ending == other.line_ending
            && self.base.as_ref().map(text) == other.base.as_ref().map(text)
            && self.local.text() == other.local.text()
            && self.remote.text() == other.remote.text()
    }
}

impl MergeInputs {
    pub fn new(
        base: Option<Arc<str>>,
        local: Arc<str>,
        remote: Arc<str>,
        line_ending: &'static str,
    ) -> Self {
        Self {
            base: base.map(InputText::new),
            local: InputText::new(local),
            remote: InputText::new(remote),
            line_ending,
        }
    }

    /// `None` for the base of a file both sides added.
    pub fn text(&self, input: MergeInput) -> Option<&InputText> {
        match input {
            MergeInput::Base => self.base.as_ref(),
            MergeInput::Local => Some(&self.local),
            MergeInput::Remote => Some(&self.remote),
        }
    }

    /// The input to read lines from that are the same in all of them.
    pub(super) fn unchanged(&self) -> MergeInput {
        if self.base.is_some() {
            MergeInput::Base
        } else {
            MergeInput::Local
        }
    }

    pub fn side(&self, side: MergeSide) -> &InputText {
        match side {
            MergeSide::Local => &self.local,
            MergeSide::Remote => &self.remote,
        }
    }

    /// The ending of every line the merge writes.
    pub fn line_ending(&self) -> &'static str {
        self.line_ending
    }

    /// `lines` of an input, with the merge's line endings.
    pub fn lines_text(&self, input: MergeInput, lines: &Range<usize>) -> String {
        let mut text = String::new();
        self.push_lines(input, lines, &mut text);
        text
    }

    pub(super) fn push_lines(&self, input: MergeInput, lines: &Range<usize>, out: &mut String) {
        if let Some(input) = self.text(input) {
            input.push_lines(lines, self.line_ending, out);
        }
    }

    /// Whether a result that ends in a line made of both sides ends with a
    /// newline.
    pub(super) fn a_side_ends_with_newline(&self) -> bool {
        self.local.text.ends_with('\n') || self.remote.text.ends_with('\n')
    }

    /// Whether a result whose last line is `last_line` ends with a newline.
    pub(super) fn ends_with_newline(&self, last_line: &str) -> bool {
        gitcomet_core::merge::merged_text_ends_with_newline(
            last_line,
            self.base.as_ref().map(|base| base.text.as_ref()),
            &self.local.text,
            &self.remote.text,
        )
    }
}

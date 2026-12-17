//! Line-start indexes and the line/byte range arithmetic built on them.

use super::*;
use crate::kit::text_model::TextModelSnapshot;

/// The first index in `0..len` for which `before` is false, where `before`
/// holds for a prefix of the range and for nothing after it.
pub(in crate::view::panes::diff) fn first_not_before(
    len: usize,
    before: impl Fn(usize) -> bool,
) -> usize {
    let (mut low, mut high) = (0, len);
    while low < high {
        let mid = low + (high - low) / 2;
        if before(mid) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low
}

pub(in crate::view::panes::diff) fn count_newlines(text: &str) -> usize {
    text.as_bytes().iter().filter(|&&b| b == b'\n').count()
}

pub(in crate::view::panes::diff) fn build_line_starts(text: &str) -> Vec<usize> {
    build_line_starts_with_count(text).0
}

pub(in crate::view::panes::diff) fn build_line_starts_with_count(
    text: &str,
) -> (Vec<usize>, usize) {
    let mut line_starts = Vec::with_capacity(text.len().saturating_div(64).saturating_add(1));
    line_starts.push(0usize);
    for (ix, byte) in text.as_bytes().iter().enumerate() {
        if *byte == b'\n' {
            line_starts.push(ix.saturating_add(1));
        }
    }
    let line_count = if text.is_empty() {
        0
    } else {
        line_starts.len()
    };
    (line_starts, line_count)
}

#[cfg(test)]
pub(in crate::view::panes::diff) fn preview_source_text_from_lines(
    lines: &[String],
    source_len: usize,
) -> SharedString {
    let mut source = lines.join("\n");
    if source.len() < source_len {
        source.push('\n');
    }
    debug_assert_eq!(
        source.len(),
        source_len,
        "preview lines/source length should only differ by an optional trailing newline",
    );
    source.into()
}

pub(in crate::view) fn preview_source_text_and_line_starts_from_lines(
    lines: &[String],
    source_len: usize,
) -> (SharedString, Arc<[usize]>) {
    if lines.is_empty() {
        debug_assert_eq!(
            source_len, 0,
            "empty preview lines should only produce empty source text",
        );
        return (SharedString::default(), Arc::default());
    }

    let mut text = String::with_capacity(source_len);
    let mut line_starts = Vec::with_capacity(lines.len().saturating_add(1));
    line_starts.push(0);
    for (ix, line) in lines.iter().enumerate() {
        text.push_str(line);
        let has_more_lines = ix + 1 < lines.len();
        let needs_trailing_newline = !has_more_lines && text.len() < source_len;
        if has_more_lines || needs_trailing_newline {
            text.push('\n');
            line_starts.push(text.len());
        }
    }
    debug_assert_eq!(
        text.len(),
        source_len,
        "preview lines/source length should only differ by an optional trailing newline",
    );
    (text.into(), Arc::from(line_starts))
}

const LINE_CAPACITY_MAX: usize = 64 * 1024;

fn line_capacity_hint(bytes: usize) -> usize {
    (bytes / 64 + 1).min(LINE_CAPACITY_MAX)
}

/// Both consumers keep a byte offset after a final LF. Only a preview
/// displays an extra empty line for it.
#[derive(Clone, Copy)]
pub(in crate::view::panes::diff) enum LineIndexMode {
    Preview,
    FileDiff,
}

pub(in crate::view::panes::diff) struct LineIndex {
    pub(in crate::view::panes::diff) source_len: usize,
    pub(in crate::view::panes::diff) starts: Arc<[usize]>,
    pub(in crate::view::panes::diff) flags: Arc<[u8]>,
}

pub(in crate::view::panes::diff) struct LineIndexBuilder {
    starts: Vec<usize>,
    flags: Vec<u8>,
    source_len: usize,
    ascii: bool,
    tabs: bool,
    trailing_cr: bool,
}

impl LineIndexBuilder {
    pub(in crate::view::panes::diff) fn new(byte_hint: usize) -> Self {
        let capacity = line_capacity_hint(byte_hint);
        Self {
            starts: Vec::with_capacity(capacity),
            flags: Vec::with_capacity(capacity),
            source_len: 0,
            ascii: true,
            tabs: false,
            trailing_cr: false,
        }
    }

    pub(in crate::view::panes::diff) fn from_text(text: &str, mode: LineIndexMode) -> LineIndex {
        let mut builder = Self::new(text.len());
        builder.feed(text.as_bytes());
        builder.finish(mode)
    }

    fn extend_line(&mut self, part: &[u8]) {
        // An LF at the start of this read can finish a CR in the last one.
        if let Some(last) = part.last() {
            self.ascii = self.ascii && part.is_ascii();
            self.tabs = self.tabs || memchr::memchr(b'\t', part).is_some();
            self.trailing_cr = *last == b'\r';
        }
    }

    fn end_line(&mut self) {
        self.flags.push(preview_line_flags_from_bools(
            self.ascii,
            self.tabs,
            self.trailing_cr,
        ));
        self.ascii = true;
        self.tabs = false;
        self.trailing_cr = false;
    }

    pub(in crate::view::panes::diff) fn feed(&mut self, chunk: &[u8]) {
        if self.starts.is_empty() && !chunk.is_empty() {
            self.starts.push(0);
        }
        let mut start = 0;
        for newline in memchr::memchr_iter(b'\n', chunk) {
            self.extend_line(&chunk[start..newline]);
            self.end_line();
            start = newline + 1;
            self.starts.push(self.source_len.saturating_add(start));
        }
        self.extend_line(&chunk[start..]);
        self.source_len = self.source_len.saturating_add(chunk.len());
    }

    pub(in crate::view::panes::diff) fn finish(mut self, mode: LineIndexMode) -> LineIndex {
        if self.source_len > 0
            && (matches!(mode, LineIndexMode::Preview)
                || self.starts.last() != Some(&self.source_len))
        {
            self.end_line();
        }
        LineIndex {
            source_len: self.source_len,
            starts: self.starts.into(),
            flags: self.flags.into(),
        }
    }
}

const PREVIEW_LINE_FLAG_ASCII_ONLY: u8 = 0b01;
const PREVIEW_LINE_FLAG_HAS_TABS: u8 = 0b10;
const PREVIEW_LINE_FLAG_TRAILING_CR: u8 = 0b100;

#[inline]
pub(in crate::view) fn preview_line_flags_for_text(text: &str) -> u8 {
    preview_line_flags_from_bools(text.is_ascii(), text.contains('\t'), text.ends_with('\r'))
}

#[inline]
pub(in crate::view) fn preview_line_flags_from_bools(
    ascii_only: bool,
    has_tabs: bool,
    trailing_cr: bool,
) -> u8 {
    let mut flags = 0u8;
    if ascii_only {
        flags |= PREVIEW_LINE_FLAG_ASCII_ONLY;
    }
    if has_tabs {
        flags |= PREVIEW_LINE_FLAG_HAS_TABS;
    }
    if trailing_cr {
        flags |= PREVIEW_LINE_FLAG_TRAILING_CR;
    }
    flags
}

#[inline]
pub(in crate::view) fn preview_line_is_ascii_without_loading(flags: u8) -> bool {
    (flags & PREVIEW_LINE_FLAG_ASCII_ONLY) != 0
}

#[inline]
pub(in crate::view) fn preview_line_has_tabs_without_loading(flags: u8) -> bool {
    (flags & PREVIEW_LINE_FLAG_HAS_TABS) != 0
}

pub(in crate::view) fn preview_line_has_trailing_cr(flags: u8) -> bool {
    (flags & PREVIEW_LINE_FLAG_TRAILING_CR) != 0
}

pub(in crate::view) fn preview_line_flags_from_source(
    text: &str,
    line_starts: &[usize],
) -> Arc<[u8]> {
    let line_count = indexed_line_count_from_len(text.len(), line_starts);
    let mut flags = Vec::with_capacity(line_count);
    for line_ix in 0..line_count {
        let range = indexed_line_byte_range(line_starts, text.len(), line_ix)
            .unwrap_or(text.len()..text.len());
        flags.push(preview_line_flags_for_text(
            text.get(range).unwrap_or_default(),
        ));
    }
    Arc::from(flags)
}

pub(in crate::view::panes::diff) fn source_line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.lines().count()
    }
}

/// Number of logical rows represented by precomputed line starts.
///
/// Uses `split('\n')` row semantics for non-empty text, so a trailing newline
/// preserves a final empty row.
pub(in crate::view) fn indexed_line_count_from_len(
    source_len: usize,
    line_starts: &[usize],
) -> usize {
    gitcomet_core::text_utils::line_count_from_starts(source_len, line_starts)
}

pub(in crate::view::panes::diff) fn indexed_line_count(text: &str, line_starts: &[usize]) -> usize {
    indexed_line_count_from_len(text.len(), line_starts)
}

pub(in crate::view) fn indexed_line_byte_range(
    line_starts: &[usize],
    source_len: usize,
    line_ix: usize,
) -> Option<Range<usize>> {
    gitcomet_core::text_utils::line_byte_range(line_starts, source_len, line_ix)
}

/// Number of logical rows produced by `split('\n')` (always at least 1).
pub(in crate::view::panes::diff) fn split_line_count(text: &str) -> usize {
    count_newlines(text).saturating_add(1)
}

/// Byte range of line content at `line_ix` (without trailing newline).
///
/// Uses `split('\n')` row semantics, so trailing newline creates a final empty row.
pub(in crate::view::panes::diff) fn line_content_byte_range_for_index(
    text: &str,
    line_ix: usize,
) -> Option<Range<usize>> {
    let line_count = split_line_count(text);
    if line_ix >= line_count {
        return None;
    }
    let line_starts = build_line_starts(text);
    let text_len = text.len();
    let start = line_starts.get(line_ix).copied().unwrap_or(text_len);
    let mut end = line_starts
        .get(line_ix.saturating_add(1))
        .copied()
        .unwrap_or(text_len)
        .min(text_len);
    if end > start && text.as_bytes().get(end.saturating_sub(1)) == Some(&b'\n') {
        end = end.saturating_sub(1);
    }
    Some(start..end)
}

/// Build insertion text for appending one logical line to output.
pub(in crate::view::panes::diff) fn append_line_insertion_text(
    existing: &str,
    line: &str,
) -> String {
    let needs_leading_newline = !existing.is_empty() && !existing.ends_with('\n');
    let mut out = String::with_capacity(
        line.len()
            .saturating_add(1)
            .saturating_add(usize::from(needs_leading_newline)),
    );
    if needs_leading_newline {
        out.push('\n');
    }
    out.push_str(line);
    out.push('\n');
    out
}

pub(in crate::view::panes::diff) fn dirty_byte_range_to_line_range(
    snapshot: &TextModelSnapshot,
    dirty_range: Range<usize>,
) -> Range<usize> {
    let start = snapshot.row_for_offset(dirty_range.start);
    let last = if dirty_range.is_empty() {
        start
    } else {
        snapshot.row_for_offset(dirty_range.end)
    };
    start..last.saturating_add(1)
}

pub(in crate::view::panes::diff) fn shifted_line_index(ix: usize, delta: isize) -> usize {
    if delta >= 0 {
        ix.saturating_add(delta as usize)
    } else {
        ix.saturating_sub((-delta) as usize)
    }
}

pub(in crate::view::panes::diff) fn line_index_for_offset(content: &str, offset: usize) -> usize {
    content[..offset.min(content.len())].matches('\n').count()
}

pub(in crate::view::panes::diff) fn slice_text_by_line_range(
    text: &str,
    line_range: Range<usize>,
) -> String {
    if line_range.start >= line_range.end || text.is_empty() {
        return String::new();
    }

    let line_starts = build_line_starts(text);

    let start_byte = line_starts
        .get(line_range.start)
        .copied()
        .unwrap_or(text.len());
    let end_byte = line_starts
        .get(line_range.end)
        .copied()
        .unwrap_or(text.len());
    if start_byte >= end_byte || start_byte >= text.len() {
        return String::new();
    }
    text[start_byte..end_byte.min(text.len())].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_capacity_is_bounded_even_for_untrusted_file_sizes() {
        assert_eq!(line_capacity_hint(0), 1);
        assert_eq!(line_capacity_hint(128), 3);
        assert_eq!(line_capacity_hint(usize::MAX), LINE_CAPACITY_MAX);
    }

    #[test]
    fn line_index_preserves_cr_tabs_and_utf8_at_every_split_and_both_eof_policies() {
        for text in [
            "",
            "\n",
            "a\n",
            "a\n\n",
            "x\r\ny\t🦀\n\r",
            "α\r\n\tb\rX\n",
            "\t€\r\n\n",
        ] {
            let expected_starts = if text.is_empty() {
                Vec::new()
            } else {
                build_line_starts(text)
            };
            for mode in [LineIndexMode::Preview, LineIndexMode::FileDiff] {
                let mut expected_flags: Vec<_> = text
                    .split_terminator('\n')
                    .map(preview_line_flags_for_text)
                    .collect();
                if text.ends_with('\n') && matches!(mode, LineIndexMode::Preview) {
                    expected_flags.push(preview_line_flags_for_text(""));
                }
                for split in 0..=text.len() {
                    let mut builder = LineIndexBuilder::new(0);
                    builder.feed(&text.as_bytes()[..split]);
                    builder.feed(&[]);
                    builder.feed(&text.as_bytes()[split..]);
                    let index = builder.finish(mode);
                    assert_eq!(index.source_len, text.len());
                    assert_eq!(&*index.starts, &expected_starts, "{text:?} at {split}");
                    assert_eq!(&*index.flags, &expected_flags, "{text:?} at {split}");
                }
            }
        }
        let empty = LineIndexBuilder::new(1024).finish(LineIndexMode::Preview);
        assert!(empty.starts.is_empty() && empty.flags.is_empty());
    }

    #[test]
    fn indexed_line_count_returns_zero_for_empty_text() {
        assert_eq!(indexed_line_count("", &[]), 0);
    }

    #[test]
    fn indexed_line_count_matches_nonempty_line_starts() {
        let text = "alpha\nbeta";
        let (line_starts, line_count) = build_line_starts_with_count(text);

        assert_eq!(line_count, 2);
        assert_eq!(indexed_line_count(text, &line_starts), 2);
    }

    #[test]
    fn indexed_line_count_preserves_trailing_empty_row() {
        let text = "alpha\nbeta\n";
        let (line_starts, line_count) = build_line_starts_with_count(text);

        assert_eq!(line_count, 3);
        assert_eq!(line_starts, vec![0, 6, 11]);
        assert_eq!(indexed_line_count(text, &line_starts), 3);
    }
}

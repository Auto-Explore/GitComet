//! Turning matches in a buffer into per-line hits with display snippets.

use super::ByteSearchMatcher;
use smallvec::SmallVec;
use std::ops::Range;

/// One matching line found by [`scan_lines`].
pub struct LineScan<'a> {
    /// 1-based line number.
    pub line: u32,
    /// The line without its line break.
    pub text: &'a [u8],
    /// Match ranges within `text`, ascending.
    pub matches: &'a [Range<usize>],
}

/// Calls `found` once per line of `buffer` that has a match. `first_line`
/// is the 1-based number of the buffer's first line. Returns the number of
/// line breaks in `buffer` only up to the last matching line, plus the
/// position counted to, so block scanners can continue counting from there.
///
/// Line numbers and line bounds are computed only around matches: a buffer
/// without a match costs one matcher pass.
pub fn scan_lines(
    matcher: &ByteSearchMatcher,
    buffer: &[u8],
    first_line: u32,
    mut found: impl FnMut(LineScan<'_>),
) -> (u32, usize) {
    let mut line = first_line;
    // Line breaks before this offset are already counted in `line`.
    let mut counted_to = 0usize;
    let mut current: Option<(usize, usize)> = None;
    let mut matches: SmallVec<[Range<usize>; 4]> = SmallVec::new();

    let mut flush = |current: &mut Option<(usize, usize)>,
                     matches: &mut SmallVec<[Range<usize>; 4]>,
                     line: u32| {
        if let Some((start, end)) = current.take() {
            let mut text = &buffer[start..end];
            if text.last() == Some(&b'\r') {
                text = &text[..text.len() - 1];
            }
            for range in matches.iter_mut() {
                *range = range.start - start..(range.end - start).min(text.len());
            }
            matches.retain(|range| range.start < range.end);
            if !matches.is_empty() {
                found(LineScan {
                    line,
                    text,
                    matches,
                });
            }
            matches.clear();
        }
    };

    matcher.for_each_match(buffer, |range| {
        if let Some((_, end)) = current
            && range.start < end
        {
            matches.push(range);
            return;
        }
        flush(&mut current, &mut matches, line);
        let start = memchr::memrchr(b'\n', &buffer[counted_to..range.start])
            .map_or(counted_to, |at| counted_to + at + 1);
        line += count_line_breaks(&buffer[counted_to..start]);
        counted_to = start;
        let end =
            memchr::memchr(b'\n', &buffer[range.end..]).map_or(buffer.len(), |at| range.end + at);
        current = Some((start, end));
        matches.push(range);
    });
    flush(&mut current, &mut matches, line);
    (line - first_line, counted_to)
}

/// Line breaks in `bytes`.
pub fn count_line_breaks(bytes: &[u8]) -> u32 {
    memchr::memchr_iter(b'\n', bytes).count() as u32
}

/// Appends `line`'s display text to `text` and its match ranges, relative to
/// the snippet, to `ranges`. Leading whitespace is dropped and a long line is
/// cut to a window around its first match, on character boundaries.
pub(super) fn push_snippet(
    text: &mut String,
    ranges: &mut Vec<Range<u32>>,
    line: &[u8],
    matches: &[Range<usize>],
    max_bytes: usize,
) -> (Range<u32>, Range<u32>) {
    let first = matches.first().map_or(0, |range| range.start);
    let indent = line
        .iter()
        .take(first)
        .take_while(|byte| byte.is_ascii_whitespace())
        .count();
    let mut start = indent;
    let mut end = line.len();
    if end - start > max_bytes {
        start = start.max(first.saturating_sub(super::SNIPPET_LEAD_BYTES));
        end = (start + max_bytes).min(line.len());
        while start < first && is_continuation(line[start]) {
            start += 1;
        }
        while end > start && end < line.len() && is_continuation(line[end]) {
            end -= 1;
        }
    }

    let snippet_start = text.len();
    let ranges_start = ranges.len();
    let mut at = start;
    for range in matches {
        let range_start = range.start.max(start);
        let range_end = range.end.min(end);
        if range_start >= range_end {
            continue;
        }
        push_lossy(text, &line[at..range_start]);
        let highlight_start = text.len() - snippet_start;
        push_lossy(text, &line[range_start..range_end]);
        ranges.push(highlight_start as u32..(text.len() - snippet_start) as u32);
        at = range_end;
    }
    if at < end {
        push_lossy(text, &line[at..end]);
    }
    (
        snippet_start as u32..text.len() as u32,
        ranges_start as u32..ranges.len() as u32,
    )
}

fn is_continuation(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

fn push_lossy(text: &mut String, bytes: &[u8]) {
    match std::str::from_utf8(bytes) {
        Ok(valid) => text.push_str(valid),
        Err(_) => text.push_str(&String::from_utf8_lossy(bytes)),
    }
}

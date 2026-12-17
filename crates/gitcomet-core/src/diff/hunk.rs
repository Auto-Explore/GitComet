//! Git's unified and combined hunk headers. Labels borrow their original
//! spelling, including omitted counts and leading zeroes.

use smallvec::SmallVec;
use std::ops::Range;

/// A signed Git range. An omitted count means one line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnifiedHunkRange<'a> {
    pub label: &'a str,
    pub start: u32,
    pub count: u32,
}

impl<'a> UnifiedHunkRange<'a> {
    fn parse(label: &'a str, prefix: char) -> Option<Self> {
        fn number(text: &str) -> Option<u32> {
            // Integer parsing alone accepts a second plus sign.
            if !text.as_bytes().first()?.is_ascii_digit() {
                return None;
            }
            text.parse().ok()
        }
        let range = label.strip_prefix(prefix)?;
        let (start, count) = match range.split_once(',') {
            Some((start, count)) => (number(start)?, number(count)?),
            None => (number(range)?, 1),
        };
        Some(Self {
            label,
            start,
            count,
        })
    }

    /// Convert one-based lines to a zero-based slice. An empty side names
    /// the gap after the numbered line, including gap zero.
    pub fn line_range(self) -> Option<Range<usize>> {
        let start = usize::try_from(self.start).ok()?;
        let start = if self.count == 0 {
            start
        } else {
            start.checked_sub(1)?
        };
        Some(start..start.checked_add(usize::try_from(self.count).ok()?)?)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnifiedHunkHeader<'a> {
    pub parents: SmallVec<[UnifiedHunkRange<'a>; 2]>,
    pub result: UnifiedHunkRange<'a>,
    /// Bytes after the closing marker, including any separating whitespace.
    /// A non-UTF-8 heading does not invalidate the coordinates.
    pub heading: &'a [u8],
}

impl<'a> UnifiedHunkHeader<'a> {
    /// A two-column consumer cannot infer which combined parent to use.
    pub fn two_way(&self) -> Option<[UnifiedHunkRange<'a>; 2]> {
        let [old] = self.parents.as_slice() else {
            return None;
        };
        Some([*old, self.result])
    }
}

/// Parse `@@ -old +new @@` or a combined header with one range per parent.
pub fn parse_unified_hunk_header(raw: &[u8]) -> Option<UnifiedHunkHeader<'_>> {
    let marker_len = raw.iter().take_while(|byte| **byte == b'@').count();
    if marker_len < 2 {
        return None;
    }
    let (marker, rest) = raw.split_at(marker_len);
    let rest = rest.strip_prefix(b" ")?;
    let end = memchr::memchr(b'@', rest)?;
    let heading = rest[end..].strip_prefix(marker)?;
    if heading.starts_with(b"@") {
        return None;
    }
    let ranges = std::str::from_utf8(rest[..end].strip_suffix(b" ")?).ok()?;
    let mut tokens = ranges.split(' ');
    let mut parents = SmallVec::new();
    for _ in 1..marker_len {
        parents.push(UnifiedHunkRange::parse(tokens.next()?, '-')?);
    }
    let result = UnifiedHunkRange::parse(tokens.next()?, '+')?;
    if tokens.next().is_some() {
        return None;
    }
    Some(UnifiedHunkHeader {
        parents,
        result,
        heading,
    })
}

//! Word-level diff ranges between two lines, capped for long lines.
use std::ops::Range;

const WORD_DIFF_MAX_BYTES_PER_SIDE: usize = 4 * 1024;
const WORD_DIFF_MAX_TOTAL_BYTES: usize = 8 * 1024;

#[cfg(test)]
type WordDiffRangePair = (Vec<Range<usize>>, Vec<Range<usize>>);
pub type CompactWordDiffRangePair = (WordDiffRanges, WordDiffRanges);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum WordDiffRanges {
    #[default]
    Empty,
    One(Range<usize>),
    Many(Box<[Range<usize>]>),
}

impl WordDiffRanges {
    fn from_vec(mut ranges: Vec<Range<usize>>) -> Self {
        match ranges.len() {
            0 => Self::Empty,
            1 => Self::One(ranges.pop().expect("single range present")),
            _ => Self::Many(ranges.into_boxed_slice()),
        }
    }

    pub fn as_slice(&self) -> &[Range<usize>] {
        match self {
            Self::Empty => &[],
            Self::One(range) => std::slice::from_ref(range),
            Self::Many(ranges) => ranges,
        }
    }

    pub fn into_vec(self) -> Vec<Range<usize>> {
        match self {
            Self::Empty => Vec::new(),
            Self::One(range) => vec![range],
            Self::Many(ranges) => ranges.into_vec(),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TokenKind {
    Whitespace,
    Other,
}

#[derive(Clone, Debug)]
struct Token {
    range: Range<usize>,
    kind: TokenKind,
}

/// Reusable buffers for `word_diff_ranges` to avoid per-call allocation overhead.
struct WordDiffBufs {
    old_tokens: Vec<Token>,
    new_tokens: Vec<Token>,
    v: Vec<isize>,
    /// Flat trace buffer: depth `d` stores `2d+1` values starting at offset `d*d`.
    trace: Vec<isize>,
    keep_old: Vec<bool>,
    keep_new: Vec<bool>,
    old_ranges: Vec<Range<usize>>,
    new_ranges: Vec<Range<usize>>,
}

impl WordDiffBufs {
    fn new() -> Self {
        Self {
            old_tokens: Vec::new(),
            new_tokens: Vec::new(),
            v: Vec::new(),
            trace: Vec::new(),
            keep_old: Vec::new(),
            keep_new: Vec::new(),
            old_ranges: Vec::new(),
            new_ranges: Vec::new(),
        }
    }
}

std::thread_local! {
    static WORD_DIFF_BUFS: std::cell::RefCell<WordDiffBufs> =
        std::cell::RefCell::new(WordDiffBufs::new());
}

/// Read trace value for depth `d` at diagonal `k`. Depth `d` stores `2d+1`
/// values (for `k` in `[-d, d]`) starting at flat offset `d*d`.
#[inline(always)]
fn trace_at(trace: &[isize], d: usize, k: isize) -> isize {
    trace[d * d + (k + d as isize) as usize]
}

#[inline(always)]
fn classify_byte(b: u8) -> u8 {
    if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
        0 // whitespace
    } else if b.is_ascii_alphanumeric() || b == b'_' {
        1 // word
    } else {
        2 // punctuation
    }
}

#[inline(always)]
fn token_range_eq(
    old_bytes: &[u8],
    old_range: &Range<usize>,
    new_bytes: &[u8],
    new_range: &Range<usize>,
) -> bool {
    old_bytes[old_range.start..old_range.end] == new_bytes[new_range.start..new_range.end]
}

/// Return the differing byte ranges after removing the longest shared prefix
/// and a non-overlapping suffix. For a result of `(start, old_end, new_end)`
/// the ranges are `start..old_end` and `start..new_end`.
///
/// The bounds may split a UTF-8 character or token. Callers working in those
/// units must round the bounds before slicing text.
#[inline]
pub fn shared_byte_affix_bounds(old_bytes: &[u8], new_bytes: &[u8]) -> (usize, usize, usize) {
    let mut prefix = 0usize;
    let shared_len = old_bytes.len().min(new_bytes.len());
    while prefix < shared_len && old_bytes[prefix] == new_bytes[prefix] {
        prefix += 1;
    }

    let mut old_end = old_bytes.len();
    let mut new_end = new_bytes.len();
    while old_end > prefix && new_end > prefix && old_bytes[old_end - 1] == new_bytes[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    (prefix, old_end, new_end)
}

#[inline(always)]
fn retreat_ascii_token_start(bytes: &[u8], mut ix: usize) -> usize {
    while ix > 0 {
        let prev_class = classify_byte(bytes[ix - 1]);
        let current_class = classify_byte(bytes[ix]);
        if prev_class == 0 || prev_class != current_class {
            break;
        }
        ix -= 1;
    }
    ix
}

#[inline(always)]
fn advance_ascii_token_end(bytes: &[u8], mut ix: usize) -> usize {
    while ix < bytes.len() {
        let prev_class = classify_byte(bytes[ix - 1]);
        let current_class = classify_byte(bytes[ix]);
        if current_class == 0 || prev_class != current_class {
            break;
        }
        ix += 1;
    }
    ix
}

#[inline(always)]
fn is_single_ascii_token_range(bytes: &[u8], range: Range<usize>) -> bool {
    if range.is_empty() {
        return true;
    }
    let class = classify_byte(bytes[range.start]);
    if class == 0 {
        return false;
    }
    bytes[range.start + 1..range.end]
        .iter()
        .all(|&byte| classify_byte(byte) == class)
}

#[inline(always)]
fn ascii_contains_punctuation(bytes: &[u8]) -> bool {
    bytes.iter().any(|&byte| classify_byte(byte) == 2)
}

fn ascii_word_diff_fast_ranges(
    old: &str,
    new: &str,
    _bufs: &mut WordDiffBufs,
) -> Option<CompactWordDiffRangePair> {
    const MIN_LOW_SIMILARITY_LINE_BYTES: usize = 24;

    if !old.is_ascii() || !new.is_ascii() || old.is_empty() || new.is_empty() {
        return None;
    }

    let old_bytes = old.as_bytes();
    let new_bytes = new.as_bytes();
    let (prefix, mut old_end, mut new_end) = shared_byte_affix_bounds(old_bytes, new_bytes);
    if prefix == old_bytes.len() && prefix == new_bytes.len() {
        return Some((WordDiffRanges::Empty, WordDiffRanges::Empty));
    }

    let shared_suffix = old_bytes.len().saturating_sub(old_end);
    let shared_bytes = prefix.saturating_add(shared_suffix);
    let min_len = old_bytes.len().min(new_bytes.len());
    let has_punctuation =
        ascii_contains_punctuation(old_bytes) || ascii_contains_punctuation(new_bytes);
    if has_punctuation
        && min_len >= MIN_LOW_SIMILARITY_LINE_BYTES
        && shared_bytes.saturating_mul(4) < min_len
    {
        // Large-file linear fallback can pair unrelated ASCII lines after an
        // insertion/deletion shift. When the two lines share very little fixed
        // context, token-level highlighting is mostly noise and burns CPU plus
        // one tiny range allocation per side.
        return Some((WordDiffRanges::Empty, WordDiffRanges::Empty));
    }
    if has_punctuation
        && min_len >= MIN_LOW_SIMILARITY_LINE_BYTES
        && shared_suffix <= 1
        && shared_bytes.saturating_mul(2) <= min_len
    {
        // Some fallback-aligned code lines share only a statement prefix and
        // almost no trailing context. Token-level Myers mostly preserves
        // punctuation and tiny literals across otherwise unrelated statements,
        // so skip those medium/large low-overlap pairs before tokenization.
        return Some((WordDiffRanges::Empty, WordDiffRanges::Empty));
    }

    let (old_differs, new_differs) = (prefix < old_end, prefix < new_end);
    let mut old_start = prefix;
    if old_differs {
        old_start = retreat_ascii_token_start(old_bytes, old_start);
        old_end = advance_ascii_token_end(old_bytes, old_end);
    }
    let mut new_start = prefix;
    if new_differs {
        new_start = retreat_ascii_token_start(new_bytes, new_start);
        new_end = advance_ascii_token_end(new_bytes, new_end);
    }
    // A token that grew or shrank (`30` -> `300`) differs on one side alone.
    // Its other side starts where it does and ends the length difference
    // earlier, which is empty for a whole token added beside others.
    if new_differs && !old_differs {
        old_start = new_start;
        old_end = new_end - (new_bytes.len() - old_bytes.len());
    } else if old_differs && !new_differs {
        new_start = old_start;
        new_end = old_end - (old_bytes.len() - new_bytes.len());
    }

    if !is_single_ascii_token_range(old_bytes, old_start..old_end)
        || !is_single_ascii_token_range(new_bytes, new_start..new_end)
    {
        return None;
    }

    let old_ranges = if old_start < old_end {
        WordDiffRanges::One(old_start..old_end)
    } else {
        WordDiffRanges::Empty
    };
    let new_ranges = if new_start < new_end {
        WordDiffRanges::One(new_start..new_end)
    } else {
        WordDiffRanges::Empty
    };
    Some((old_ranges, new_ranges))
}

/// One span per run of tokens the diff did not match, trimmed of whitespace at
/// its ends, so `AS MOC` is one highlight. A matched token ends the run.
fn push_unmatched_token_spans(
    tokens: &[Token],
    is_matched: impl Fn(usize) -> bool,
    out: &mut Vec<Range<usize>>,
) {
    out.clear();
    let mut span: Option<Range<usize>> = None;
    for (ix, token) in tokens.iter().enumerate() {
        if is_matched(ix) {
            out.extend(span.take());
        } else if token.kind == TokenKind::Other {
            span = Some(match span {
                Some(span) => span.start..token.range.end,
                None => token.range.clone(),
            });
        }
    }
    out.extend(span);
}

fn tokenize_for_word_diff_into(s: &str, max_tokens: usize, out: &mut Vec<Token>) {
    out.clear();
    if max_tokens == 0 {
        return;
    }

    let bytes = s.as_bytes();
    if s.is_ascii() {
        // Fast path: byte-level tokenization for ASCII strings.
        let len = bytes.len();
        let mut i = 0;
        while i < len {
            let start = i;
            let class = classify_byte(bytes[i]);
            let kind = if class == 0 {
                TokenKind::Whitespace
            } else {
                TokenKind::Other
            };
            i += 1;
            while i < len && classify_byte(bytes[i]) == class {
                i += 1;
            }
            out.push(Token {
                range: start..i,
                kind,
            });
            if out.len() >= max_tokens {
                return;
            }
        }
        return;
    }

    // Slow path: char-based tokenization for non-ASCII strings.
    fn classify_char(c: char) -> (u8, TokenKind) {
        if c.is_whitespace() {
            return (0, TokenKind::Whitespace);
        }
        if c.is_alphanumeric() || c == '_' {
            return (1, TokenKind::Other);
        }
        (2, TokenKind::Other)
    }

    let mut it = s.char_indices().peekable();
    while let Some((start, ch)) = it.next() {
        let (class, kind) = classify_char(ch);
        let mut end = start + ch.len_utf8();
        while let Some(&(next_start, next_ch)) = it.peek() {
            let (next_class, _) = classify_char(next_ch);
            if next_class != class {
                break;
            }
            it.next();
            end = next_start + next_ch.len_utf8();
        }
        out.push(Token {
            range: start..end,
            kind,
        });
        if out.len() >= max_tokens {
            return;
        }
    }
}

/// In-place coalescing: sorts `ranges`, deduplicates overlaps, and keeps the
/// common 0/1-range cases inline.
fn coalesce_ranges_in_place(ranges: &mut Vec<Range<usize>>) -> WordDiffRanges {
    if ranges.len() <= 1 {
        return WordDiffRanges::from_vec(ranges.clone());
    }
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut write = 0usize;
    for read in 1..ranges.len() {
        if ranges[read].start <= ranges[write].end {
            let new_end = ranges[read].end;
            ranges[write].end = ranges[write].end.max(new_end);
        } else {
            write += 1;
            ranges[write] = ranges[read].clone();
        }
    }
    ranges.truncate(write + 1);
    WordDiffRanges::from_vec(ranges.clone())
}

#[cfg(test)]
pub(super) fn word_diff_ranges(old: &str, new: &str) -> WordDiffRangePair {
    WORD_DIFF_BUFS.with(|cell| {
        let mut bufs = cell.borrow_mut();
        let (old_ranges, new_ranges) = word_diff_ranges_with_bufs(old, new, &mut bufs);
        (old_ranges.into_vec(), new_ranges.into_vec())
    })
}

fn word_diff_ranges_with_bufs(
    old: &str,
    new: &str,
    bufs: &mut WordDiffBufs,
) -> CompactWordDiffRangePair {
    const MAX_TOKENS: usize = 128;
    /// Maximum Myers edit depth before falling back to affix diff. When the
    /// edit distance exceeds this, the token-level diff is mostly noise rather
    /// than useful word highlighting. Capping at 48 bounds worst-case work per
    /// line pair to O(48 * 257) ≈ 12K operations instead of O(256²) ≈ 65K.
    const MAX_EDIT_DEPTH: usize = 48;
    if let Some(ranges) = ascii_word_diff_fast_ranges(old, new, bufs) {
        return ranges;
    }
    tokenize_for_word_diff_into(old, MAX_TOKENS + 1, &mut bufs.old_tokens);
    tokenize_for_word_diff_into(new, MAX_TOKENS + 1, &mut bufs.new_tokens);
    if bufs.old_tokens.len() > MAX_TOKENS || bufs.new_tokens.len() > MAX_TOKENS {
        return fallback_affix_diff_ranges(old, new);
    }
    if bufs.old_tokens.is_empty() || bufs.new_tokens.is_empty() {
        return fallback_affix_diff_ranges(old, new);
    }

    let old_bytes = old.as_bytes();
    let new_bytes = new.as_bytes();

    // Most edited code lines still share long token prefixes/suffixes. Trim
    // them so the Myers core only sees the changed middle.
    let mut prefix = 0usize;
    let shared_prefix_limit = bufs.old_tokens.len().min(bufs.new_tokens.len());
    while prefix < shared_prefix_limit
        && token_range_eq(
            old_bytes,
            &bufs.old_tokens[prefix].range,
            new_bytes,
            &bufs.new_tokens[prefix].range,
        )
    {
        prefix += 1;
    }

    let mut old_end = bufs.old_tokens.len();
    let mut new_end = bufs.new_tokens.len();
    while old_end > prefix
        && new_end > prefix
        && token_range_eq(
            old_bytes,
            &bufs.old_tokens[old_end - 1].range,
            new_bytes,
            &bufs.new_tokens[new_end - 1].range,
        )
    {
        old_end -= 1;
        new_end -= 1;
    }

    let old_tokens = &bufs.old_tokens[prefix..old_end];
    let new_tokens = &bufs.new_tokens[prefix..new_end];
    if old_tokens.is_empty() || new_tokens.is_empty() {
        push_unmatched_token_spans(old_tokens, |_| false, &mut bufs.old_ranges);
        push_unmatched_token_spans(new_tokens, |_| false, &mut bufs.new_ranges);
        return (
            coalesce_ranges_in_place(&mut bufs.old_ranges),
            coalesce_ranges_in_place(&mut bufs.new_ranges),
        );
    }

    let n = old_tokens.len() as isize;
    let m = new_tokens.len() as isize;
    let max = (n + m) as usize;
    let depth_limit = max.min(MAX_EDIT_DEPTH);
    let offset = max as isize;

    let Some(v_size) = max.checked_mul(2).and_then(|v| v.checked_add(1)) else {
        return fallback_affix_diff_ranges(old, new);
    };

    // Reuse v buffer.
    bufs.v.clear();
    bufs.v.resize(v_size, 0);
    let v = &mut bufs.v;

    // Flat trace buffer: depth d stores 2d+1 values starting at offset d*d.
    // Total for depth 0..D: (D+1)^2.
    bufs.trace.clear();

    let mut final_d = 0usize;
    let mut done = false;
    for d in 0..=depth_limit {
        for k in (-(d as isize)..=(d as isize)).step_by(2) {
            let k_ix = (k + offset) as usize;
            let x = if k == -(d as isize)
                || (k != d as isize && v[(k - 1 + offset) as usize] < v[(k + 1 + offset) as usize])
            {
                v[(k + 1 + offset) as usize]
            } else {
                v[(k - 1 + offset) as usize] + 1
            };

            let mut x = x;
            let mut y = x - k;
            while x < n
                && y < m
                && token_range_eq(
                    old_bytes,
                    &old_tokens[x as usize].range,
                    new_bytes,
                    &new_tokens[y as usize].range,
                )
            {
                x += 1;
                y += 1;
            }

            v[k_ix] = x;
            if x >= n && y >= m {
                done = true;
                break;
            }
        }

        // Append this depth's v-values to the flat trace buffer.
        let trace = &mut bufs.trace;
        let d_isize = d as isize;
        for k in -d_isize..=d_isize {
            trace.push(v[(k + offset) as usize]);
        }
        final_d = d;
        if done {
            break;
        }
    }

    // If we hit the depth limit without finding the full edit path, the lines
    // are too dissimilar for useful word-level highlighting — fall back to the
    // cheaper prefix/suffix diff.
    if !done {
        return fallback_affix_diff_ranges(old, new);
    }

    // Backtrace to find kept tokens.
    bufs.keep_old.clear();
    bufs.keep_old.resize(bufs.old_tokens.len(), false);
    bufs.keep_new.clear();
    bufs.keep_new.resize(bufs.new_tokens.len(), false);

    let mut x = n;
    let mut y = m;

    for d in (1..=final_d).rev() {
        let d_isize = d as isize;
        // Read from trace at depth d-1.
        let prev_d = d - 1;
        let k = x - y;
        let prev_k = if k == -d_isize
            || (k != d_isize
                && trace_at(&bufs.trace, prev_d, k - 1) < trace_at(&bufs.trace, prev_d, k + 1))
        {
            k + 1
        } else {
            k - 1
        };

        let prev_x = trace_at(&bufs.trace, prev_d, prev_k);
        let prev_y = prev_x - prev_k;

        while x > prev_x && y > prev_y {
            bufs.keep_old[(x - 1) as usize] = true;
            bufs.keep_new[(y - 1) as usize] = true;
            x -= 1;
            y -= 1;
        }

        if x == prev_x {
            y -= 1;
        } else {
            x -= 1;
        }
    }

    while x > 0 && y > 0 {
        if !token_range_eq(
            old_bytes,
            &old_tokens[(x - 1) as usize].range,
            new_bytes,
            &new_tokens[(y - 1) as usize].range,
        ) {
            break;
        }
        bufs.keep_old[(x - 1) as usize] = true;
        bufs.keep_new[(y - 1) as usize] = true;
        x -= 1;
        y -= 1;
    }

    push_unmatched_token_spans(old_tokens, |ix| bufs.keep_old[ix], &mut bufs.old_ranges);
    push_unmatched_token_spans(new_tokens, |ix| bufs.keep_new[ix], &mut bufs.new_ranges);

    (
        coalesce_ranges_in_place(&mut bufs.old_ranges),
        coalesce_ranges_in_place(&mut bufs.new_ranges),
    )
}

fn exceeds_word_diff_cap(old_len: usize, new_len: usize) -> bool {
    old_len > WORD_DIFF_MAX_BYTES_PER_SIDE
        || new_len > WORD_DIFF_MAX_BYTES_PER_SIDE
        || old_len.saturating_add(new_len) > WORD_DIFF_MAX_TOTAL_BYTES
}

pub fn capped_word_diff_ranges(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_ranges, new_ranges) = compact_capped_word_diff_ranges(old, new);
    (old_ranges.into_vec(), new_ranges.into_vec())
}

pub fn capped_word_diff_ranges_for_file_diff_texts(
    old: &crate::file_diff::FileDiffLineText,
    new: &crate::file_diff::FileDiffLineText,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if exceeds_word_diff_cap(old.len(), new.len()) {
        return (Vec::new(), Vec::new());
    }

    capped_word_diff_ranges(old.as_ref(), new.as_ref())
}

/// [`capped_word_diff_ranges`] with letter case ignored: a token that differs
/// only in case is not reported.
pub fn capped_word_diff_ranges_ignoring_case(
    old: &str,
    new: &str,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    // Folding copies the line, so an oversized one is refused first.
    if exceeds_word_diff_cap(old.len(), new.len()) {
        return (Vec::new(), Vec::new());
    }

    capped_word_diff_ranges(&fold_case(old), &fold_case(new))
}

/// [`capped_word_diff_ranges_for_file_diff_texts`] with letter case ignored.
pub fn capped_word_diff_ranges_for_file_diff_texts_ignoring_case(
    old: &crate::file_diff::FileDiffLineText,
    new: &crate::file_diff::FileDiffLineText,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if exceeds_word_diff_cap(old.len(), new.len()) {
        return (Vec::new(), Vec::new());
    }

    capped_word_diff_ranges_ignoring_case(old.as_ref(), new.as_ref())
}

/// Whether two lines are equal once letter case is ignored.
pub fn eq_ignoring_case(a: &str, b: &str) -> bool {
    // Folding keeps every character's encoded length, so equal lines are
    // equally long.
    if a.len() != b.len() {
        return false;
    }
    a.eq_ignore_ascii_case(b)
        || (!(a.is_ascii() && b.is_ascii())
            && a.chars()
                .map(fold_case_char)
                .eq(b.chars().map(fold_case_char)))
}

/// Folds `c` to the lowercase of its uppercase, so `ς` meets `σ` and `µ`
/// meets `μ`, else to its lowercase, and only where that keeps its encoded
/// length: folded text keeps the original's byte offsets. A character whose
/// folds change length compares by exact value.
#[inline]
fn fold_case_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let same_length = |folded: &char| folded.len_utf8() == c.len_utf8();
    single_char(c.to_uppercase())
        .and_then(|upper| single_char(upper.to_lowercase()))
        .filter(same_length)
        .or_else(|| single_char(c.to_lowercase()).filter(same_length))
        .unwrap_or(c)
}

fn single_char(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next();
    first.filter(|_| chars.next().is_none())
}

pub(crate) fn fold_case(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.is_ascii() {
        return text.chars().map(fold_case_char).collect::<String>().into();
    }
    if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
        text.to_ascii_lowercase().into()
    } else {
        text.into()
    }
}

pub fn compact_capped_word_diff_ranges(old: &str, new: &str) -> CompactWordDiffRangePair {
    if exceeds_word_diff_cap(old.len(), new.len()) {
        return (WordDiffRanges::Empty, WordDiffRanges::Empty);
    }

    WORD_DIFF_BUFS.with(|cell| {
        let mut bufs = cell.borrow_mut();
        word_diff_ranges_with_bufs(old, new, &mut bufs)
    })
}

fn fallback_affix_diff_ranges(old: &str, new: &str) -> CompactWordDiffRangePair {
    let mut prefix = 0usize;
    for ((old_ix, old_ch), (_new_ix, new_ch)) in old.char_indices().zip(new.char_indices()) {
        if old_ch != new_ch {
            break;
        }
        prefix = old_ix + old_ch.len_utf8();
    }

    let mut suffix = 0usize;
    let old_tail = &old[prefix.min(old.len())..];
    let new_tail = &new[prefix.min(new.len())..];
    for (old_ch, new_ch) in old_tail.chars().rev().zip(new_tail.chars().rev()) {
        if old_ch != new_ch {
            break;
        }
        suffix += old_ch.len_utf8();
    }

    let old_mid_start = prefix.min(old.len());
    let old_mid_end = old.len().saturating_sub(suffix).max(old_mid_start);
    let new_mid_start = prefix.min(new.len());
    let new_mid_end = new.len().saturating_sub(suffix).max(new_mid_start);

    let old_ranges = if old_mid_end > old_mid_start {
        WordDiffRanges::One(Range {
            start: old_mid_start,
            end: old_mid_end,
        })
    } else {
        WordDiffRanges::Empty
    };
    let new_ranges = if new_mid_end > new_mid_start {
        WordDiffRanges::One(Range {
            start: new_mid_start,
            end: new_mid_end,
        })
    } else {
        WordDiffRanges::Empty
    };
    (old_ranges, new_ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn shared_affixes_do_not_overlap_or_round_to_character_boundaries() {
        for (old, new, bounds) in [
            ("", "", (0, 0, 0)),
            ("", "abc", (0, 0, 3)),
            ("abc", "", (0, 3, 0)),
            ("same", "same", (4, 4, 4)),
            ("aaaa", "aa", (2, 4, 2)),
            ("one", "oneone", (3, 3, 6)),
            ("abc", "xabc", (0, 0, 1)),
            ("abc", "axxc", (1, 2, 3)),
            ("é", "ê", (1, 2, 2)),
            ("À", "Ā", (0, 1, 1)),
        ] {
            assert_eq!(
                shared_byte_affix_bounds(old.as_bytes(), new.as_bytes()),
                bounds,
                "{old:?} -> {new:?}"
            );
        }
        let prefix = "p".repeat(128 * 1024);
        let suffix = "s".repeat(96 * 1024);
        let old = format!("{prefix}old{suffix}");
        let new = format!("{prefix}replacement{suffix}");
        assert_eq!(
            shared_byte_affix_bounds(old.as_bytes(), new.as_bytes()),
            (prefix.len(), prefix.len() + 3, prefix.len() + 11)
        );
    }

    #[test]
    fn word_diff_ranges_highlights_changed_tokens() {
        let (old, new) = ("let x = 1;", "let x = 2;");
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);
        assert_eq!(
            old_ranges
                .iter()
                .map(|r| &old[r.clone()])
                .collect::<Vec<_>>(),
            vec!["1"]
        );
        assert_eq!(
            new_ranges
                .iter()
                .map(|r| &new[r.clone()])
                .collect::<Vec<_>>(),
            vec!["2"]
        );
    }

    #[test]
    fn capped_word_diff_ranges_matches_word_diff_for_small_inputs() {
        let (old, new) = ("let x = 1;", "let x = 2;");
        let (a_old, a_new) = word_diff_ranges(old, new);
        let (b_old, b_new) = capped_word_diff_ranges(old, new);
        assert_eq!(a_old, b_old);
        assert_eq!(a_new, b_new);
    }

    #[test]
    fn capped_word_diff_ranges_skips_huge_inputs() {
        let old = "a".repeat(WORD_DIFF_MAX_TOTAL_BYTES + 1);
        let new = format!("{old}x");
        let (old_ranges, new_ranges) = capped_word_diff_ranges(&old, &new);
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn capped_word_diff_ranges_for_file_diff_texts_checks_len_before_loading() {
        let old = crate::file_diff::FileDiffLineText::file_slice(
            std::sync::Arc::new(std::path::PathBuf::from("/definitely/missing/gitcomet-old")),
            0..WORD_DIFF_MAX_BYTES_PER_SIDE.saturating_add(1),
            true,
            false,
        );
        let new = crate::file_diff::FileDiffLineText::from("small");

        let (old_ranges, new_ranges) = capped_word_diff_ranges_for_file_diff_texts(&old, &new);
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn word_diff_ranges_handles_unicode_safely() {
        let (old, new) = ("aé", "aê");
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);
        assert_eq!(
            old_ranges
                .iter()
                .map(|r| &old[r.clone()])
                .collect::<Vec<_>>(),
            vec!["aé"]
        );
        assert_eq!(
            new_ranges
                .iter()
                .map(|r| &new[r.clone()])
                .collect::<Vec<_>>(),
            vec!["aê"]
        );
    }

    #[test]
    fn word_diff_ranges_falls_back_for_large_inputs() {
        let old = "a".repeat(2048);
        let new = format!("{old}x");
        let (old_ranges, new_ranges) = word_diff_ranges(&old, &new);
        assert!(old_ranges.len() <= 1);
        assert!(new_ranges.len() <= 1);
    }

    #[test]
    fn word_diff_ranges_outputs_are_ordered_and_utf8_safe() {
        let (old, new) = ("aé b", "aê  b");
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);

        for r in &old_ranges {
            assert!(r.start <= r.end);
            assert!(r.end <= old.len());
            assert!(old.is_char_boundary(r.start));
            assert!(old.is_char_boundary(r.end));
        }
        for w in old_ranges.windows(2) {
            assert!(w[0].end <= w[1].start);
        }

        for r in &new_ranges {
            assert!(r.start <= r.end);
            assert!(r.end <= new.len());
            assert!(new.is_char_boundary(r.start));
            assert!(new.is_char_boundary(r.end));
        }
        for w in new_ranges.windows(2) {
            assert!(w[0].end <= w[1].start);
        }
    }

    #[test]
    fn word_diff_ranges_empty_inputs_do_not_panic() {
        let (old_ranges, new_ranges) = word_diff_ranges("", "");
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn word_diff_ranges_insert_only_reports_new_tokens() {
        let (old_ranges, new_ranges) = word_diff_ranges("", "hello world");
        assert!(old_ranges.is_empty());
        assert_eq!(new_ranges, vec![0.."hello world".len()]);
    }

    #[test]
    fn word_diff_ranges_delete_only_reports_old_tokens() {
        let (old_ranges, new_ranges) = word_diff_ranges("hello world", "");
        assert!(new_ranges.is_empty());
        assert_eq!(old_ranges, vec![0.."hello world".len()]);
    }

    #[test]
    fn word_diff_ranges_single_ascii_token_fast_path_marks_whole_token() {
        let (old, new) = ("value123", "value456");
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);

        assert_eq!(old_ranges, vec![0..old.len()]);
        assert_eq!(new_ranges, vec![0..new.len()]);
    }

    /// A token that only grew or shrank shares all of one side with the
    /// other, so that side had no highlight at all.
    #[test]
    fn a_token_that_grew_or_shrank_is_marked_on_both_sides() {
        // Past the token diff's limit a line has only this path to name the token.
        let long_line = "word ".repeat(200);
        let cases = [
            (
                "timeout: 30".to_string(),
                "timeout: 300".to_string(),
                "30",
                "300",
            ),
            (
                "timeout: 300".to_string(),
                "timeout: 30".to_string(),
                "300",
                "30",
            ),
            (
                "let count = 1;".to_string(),
                "let counter = 1;".to_string(),
                "count",
                "counter",
            ),
            (
                "let precount = 1;".to_string(),
                "let count = 1;".to_string(),
                "precount",
                "count",
            ),
            (
                format!("{long_line}30"),
                format!("{long_line}300"),
                "30",
                "300",
            ),
        ];
        for (old, new, old_token, new_token) in &cases {
            let (old_ranges, new_ranges) = word_diff_ranges(old, new);
            let marked = |text: &str, ranges: Vec<Range<usize>>| {
                ranges
                    .into_iter()
                    .map(|range| text[range].to_string())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                (marked(old, old_ranges), marked(new, new_ranges)),
                (vec![old_token.to_string()], vec![new_token.to_string()]),
                "{old_token:?} -> {new_token:?}"
            );
        }
    }

    /// A whole token added beside others leaves the old side unmarked.
    #[test]
    fn an_inserted_token_marks_only_its_own_side() {
        let (old_ranges, new_ranges) = word_diff_ranges("return a;", "return !a;");
        assert!(old_ranges.is_empty());
        assert_eq!(new_ranges.len(), 1);
        assert_eq!(&"return !a;"[new_ranges[0].clone()], "!");
    }

    #[test]
    fn compact_capped_word_diff_ranges_keeps_single_ascii_token_inline() {
        let (old, new) = ("value123", "value456");
        let (old_ranges, new_ranges) = compact_capped_word_diff_ranges(old, new);

        assert!(matches!(old_ranges, WordDiffRanges::One(_)));
        assert!(matches!(new_ranges, WordDiffRanges::One(_)));
        assert_eq!(old_ranges.as_slice().len(), 1);
        assert_eq!(old_ranges.as_slice()[0], 0..old.len());
        assert_eq!(new_ranges.as_slice().len(), 1);
        assert_eq!(new_ranges.as_slice()[0], 0..new.len());
    }

    #[test]
    fn word_diff_ranges_skips_noisy_ascii_pairs_with_tiny_shared_affixes() {
        let old = "let ctx_0_0 = \"context line 0\";";
        let new = "match opt_1 { Some(v) => v, None => 0 }";
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);

        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn word_diff_ranges_skips_shifted_ascii_statement_pairs_with_short_shared_suffix() {
        let old = "let shared_1 = compute_local(1);";
        let new = "let shared_1_tail = 1 + 2;";
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);

        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn word_diff_ranges_many_edits_near_token_limit() {
        fn words(prefix: &str, count: usize) -> String {
            (0..count)
                .map(|ix| format!("{prefix}{ix}"))
                .collect::<Vec<_>>()
                .join(" ")
        }

        // 64 words produce 127 tokens (words + spaces), staying below the 128-token limit.
        // All 64 words differ → edit distance = 128 (delete 64 + insert 64), which exceeds
        // MAX_EDIT_DEPTH. The depth-bounded Myers falls back to affix diff, returning
        // one range covering the entire text (correct: the whole line is changed).
        let old = words("old", 64);
        let new = words("new", 64);
        let (old_ranges, new_ranges) = word_diff_ranges(&old, &new);

        // Affix fallback strips any common suffix (here: "63") and returns
        // one range covering the differing middle.
        assert_eq!(old_ranges.len(), 1, "affix fallback produces one range");
        assert_eq!(new_ranges.len(), 1, "affix fallback produces one range");
        assert!(old_ranges[0].start == 0);
        assert!(new_ranges[0].start == 0);
        // The exact end depends on common-suffix stripping, but both ranges
        // should cover most of the text.
        assert!(old_ranges[0].end > old.len() / 2);
        assert!(new_ranges[0].end > new.len() / 2);
    }

    #[test]
    fn word_diff_ranges_moderate_edits_within_depth_limit() {
        fn words(prefix: &str, count: usize) -> String {
            (0..count)
                .map(|ix| format!("{prefix}{ix}"))
                .collect::<Vec<_>>()
                .join(" ")
        }

        // 16 different words + 16 identical words: edit distance is small enough
        // that Myers completes within the depth limit.
        let old_part = words("old", 16);
        let shared_part = words("shared", 16);
        let old = format!("{old_part} {shared_part}");
        let new_part = words("new", 16);
        let new = format!("{new_part} {shared_part}");
        let (old_ranges, new_ranges) = word_diff_ranges(&old, &new);

        // Should produce 16 individual word ranges (the non-shared words).
        assert_eq!(old_ranges.len(), 16);
        assert_eq!(new_ranges.len(), 16);
        assert_eq!(&old[old_ranges[0].clone()], "old0");
        assert_eq!(&new[new_ranges[0].clone()], "new0");
    }

    #[test]
    fn word_diff_ranges_long_shared_affixes_stay_precise() {
        fn words(prefix: &str, count: usize) -> String {
            (0..count)
                .map(|ix| format!("{prefix}{ix}"))
                .collect::<Vec<_>>()
                .join(" ")
        }

        let shared_prefix = words("shared_prefix_", 24);
        let shared_suffix = words("shared_suffix_", 24);
        let old = format!("{shared_prefix} changed_old {shared_suffix}");
        let new = format!("{shared_prefix} changed_new {shared_suffix}");
        let (old_ranges, new_ranges) = word_diff_ranges(&old, &new);

        assert_eq!(old_ranges.len(), 1);
        assert_eq!(new_ranges.len(), 1);
        assert_eq!(&old[old_ranges[0].clone()], "changed_old");
        assert_eq!(&new[new_ranges[0].clone()], "changed_new");
    }

    #[test]
    fn word_diff_ranges_ignores_whitespace_only_edits() {
        let old = "let x = 1;";
        let new = "let  x = 1;";
        let (old_ranges, new_ranges) = word_diff_ranges(old, new);
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    fn changed<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
        ranges.iter().map(|range| &text[range.clone()]).collect()
    }

    fn changed_both<'a>(old: &'a str, new: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        let (old_ranges, new_ranges) = capped_word_diff_ranges(old, new);
        (changed(old, &old_ranges), changed(new, &new_ranges))
    }

    /// #870: only `old` stands out on the left and only `new` on the right.
    #[test]
    fn a_changed_word_marks_only_itself_on_each_side() {
        assert_eq!(
            changed_both("this is old text", "this is new text"),
            (vec!["old"], vec!["new"])
        );
    }

    /// #870: a change that only deletes a prefix marks it on the left only.
    #[test]
    fn a_deleted_prefix_marks_only_the_old_side() {
        assert_eq!(
            changed_both("archive.format(value)", "format(value)"),
            (vec!["archive."], vec![])
        );
        assert_eq!(
            changed_both("format(value)", "archive.format(value)"),
            (vec![], vec!["archive."])
        );
    }

    /// An inserted phrase is one span, not a box per word.
    #[test]
    fn an_inserted_phrase_is_one_span() {
        assert_eq!(
            changed_both("this is text", "this is very new text"),
            (vec![], vec!["very new"])
        );
        assert_eq!(changed_both("foo(a)", "foo(a, b)"), (vec![], vec![", b"]));
    }

    /// Changed words that only inserted whitespace separates join into one
    /// span; whitespace both sides share still separates them.
    #[test]
    fn changed_words_join_across_inserted_whitespace_only() {
        assert_eq!(
            changed_both(
                "INNER JOIN dbo.MobileOperatorCountries ON pk_CountryID = MOG.fk_CountryID",
                "INNER JOIN dbo.MobileOperatorCountries AS MOC ON MOC.pk_CountryID = MOG.fk_CountryID",
            ),
            (vec![], vec!["AS MOC", "MOC."])
        );
        assert_eq!(
            changed_both("keep old one old two keep", "keep new one new two keep"),
            (vec!["old", "old"], vec!["new", "new"])
        );
    }

    #[test]
    fn ignoring_case_reports_no_ranges_for_case_only_edits() {
        let (old_ranges, new_ranges) =
            capped_word_diff_ranges_ignoring_case("SELECT name", "select name");
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());

        // The same pair differs when case counts.
        let (old_ranges, new_ranges) = capped_word_diff_ranges("SELECT name", "select name");
        assert_eq!(changed("SELECT name", &old_ranges), vec!["SELECT"]);
        assert_eq!(changed("select name", &new_ranges), vec!["select"]);
    }

    #[test]
    fn ignoring_case_still_reports_other_changed_tokens() {
        let (old, new) = ("SELECT name FROM Users", "select email from Users");
        let (old_ranges, new_ranges) = capped_word_diff_ranges_ignoring_case(old, new);
        assert_eq!(changed(old, &old_ranges), vec!["name"]);
        assert_eq!(changed(new, &new_ranges), vec!["email"]);
    }

    #[test]
    fn ignoring_case_ranges_index_the_original_non_ascii_text() {
        let (old, new) = ("ÄRGER über Öl", "ärger ÜBER Wein");
        let (old_ranges, new_ranges) = capped_word_diff_ranges_ignoring_case(old, new);
        assert_eq!(changed(old, &old_ranges), vec!["Öl"]);
        assert_eq!(changed(new, &new_ranges), vec!["Wein"]);
    }

    #[test]
    fn ignoring_case_checks_file_diff_text_len_before_loading() {
        let old = crate::file_diff::FileDiffLineText::file_slice(
            std::sync::Arc::new(std::path::PathBuf::from("/definitely/missing/gitcomet-old")),
            0..WORD_DIFF_MAX_BYTES_PER_SIDE.saturating_add(1),
            true,
            false,
        );
        let new = crate::file_diff::FileDiffLineText::from("small");

        let (old_ranges, new_ranges) =
            capped_word_diff_ranges_for_file_diff_texts_ignoring_case(&old, &new);
        assert!(old_ranges.is_empty());
        assert!(new_ranges.is_empty());
    }

    #[test]
    fn eq_ignoring_case_compares_letters_without_case() {
        assert!(eq_ignoring_case("SELECT name", "select NAME"));
        assert!(eq_ignoring_case("Größe ΑΒΓ Жук", "GRÖßE αβγ жУК"));
        assert!(eq_ignoring_case("", ""));

        assert!(!eq_ignoring_case("select name", "select email"));
        assert!(!eq_ignoring_case("select  name", "select name"));
        assert!(!eq_ignoring_case("naïve", "naive"));
    }

    #[test]
    fn eq_ignoring_case_keeps_characters_whose_lowercase_changes_length() {
        // U+212A KELVIN SIGN lowercases to the shorter ASCII `k`; folding it
        // would move every later offset.
        assert_eq!(fold_case("\u{212A}elvin"), "\u{212A}elvin");
        assert!(!eq_ignoring_case("\u{212A}", "k"));
        assert!(eq_ignoring_case("\u{212A}A", "\u{212A}a"));
    }

    /// Lowercasing alone left final sigma `ς` apart from `σ`, the lowercase
    /// of `Σ`, so `ΟΣ` and `ος` differed.
    #[test]
    fn ignoring_case_matches_greek_final_sigma() {
        assert!(eq_ignoring_case("ΟΣ", "ος"));
        assert!(eq_ignoring_case("σ", "ς"));

        let (old_ranges, new_ranges) = capped_word_diff_ranges_ignoring_case("ΟΣ x", "ος y");
        assert_eq!(changed("ΟΣ x", &old_ranges), vec!["x"]);
        assert_eq!(changed("ος y", &new_ranges), vec!["y"]);
    }

    /// Every single-character upper or lower form that keeps a character's
    /// encoded length folds with it.
    #[test]
    fn fold_case_char_joins_every_same_length_case_form() {
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            for form in [single_char(c.to_lowercase()), single_char(c.to_uppercase())] {
                let Some(form) = form.filter(|form| form.len_utf8() == c.len_utf8()) else {
                    continue;
                };
                assert_eq!(
                    fold_case_char(c),
                    fold_case_char(form),
                    "U+{:04X} and U+{:04X}",
                    u32::from(c),
                    u32::from(form)
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn perf_word_diff_ranges_smoke() {
        let old = "fn foo(a: i32, b: i32) -> i32 { a + b }";
        let new = "fn foo(a: i32, b: i32) -> i32 { a - b }";
        let start = Instant::now();
        for _ in 0..200_000 {
            let _ = word_diff_ranges(old, new);
        }
        eprintln!("word_diff_ranges: {:?}", start.elapsed());
    }
}

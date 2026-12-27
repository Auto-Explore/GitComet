use super::MarkerSize;
use std::collections::hash_map::Entry;
use std::ops::Range;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedConflictBlockRanges {
    pub marker_start: usize,
    pub marker_end: usize,
    pub base: Option<Range<usize>>,
    pub ours: Range<usize>,
    pub theirs: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ParsedConflictSegmentRanges {
    Text(Range<usize>),
    Conflict(ParsedConflictBlockRanges),
}

struct LineCursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> LineCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn next(&mut self) -> Option<(Range<usize>, &'a [u8])> {
        if self.offset >= self.bytes.len() {
            return None;
        }
        let start = self.offset;
        self.offset = memchr::memchr(b'\n', &self.bytes[start..])
            .map_or(self.bytes.len(), |relative| start + relative + 1);
        Some((start..self.offset, &self.bytes[start..self.offset]))
    }
}

/// A conflict block whose closing marker did not come yet.
struct OpenBlock {
    start: usize,
    /// Where the lines of `theirs` start, below the separator.
    theirs: Option<usize>,
}

/// How long the markers of the conflicts in `text` are: the longest length that
/// closes a complete block.
///
/// Git writes markers of exactly the file's size. Content can hold marker-like
/// lines of other lengths, such as a Markdown `=======` underline or a
/// decorative `<<<<<<<<<<`, so a block is only read from lines of one length.
/// GitComet's own marker projections use a size longer than any run in the
/// content, which makes them win here.
///
/// Blocks that are known to be content only count when there are no others.
///
/// One pass with a state per length, so no input makes this quadratic.
fn written_marker_length(
    text: &[u8],
    size: MarkerSize,
    is_content: impl Fn(Range<usize>) -> bool,
) -> Option<usize> {
    let mut open = rustc_hash::FxHashMap::<usize, OpenBlock>::default();
    let (mut longest, mut longest_content) = (None, None);
    let mut it = LineCursor::new(text);
    while let Some((range, line)) = it.next() {
        let Some(&marker @ (b'<' | b'=' | b'>')) = line.first() else {
            continue;
        };
        let Some(length) = size.marker_in(line, marker) else {
            continue;
        };
        match marker {
            // An opener inside an open block is content, so keep its phase.
            b'<' => {
                open.entry(length).or_insert(OpenBlock {
                    start: range.start,
                    theirs: None,
                });
            }
            b'=' => {
                if let Some(block) = open.get_mut(&length) {
                    block.theirs.get_or_insert(range.end);
                }
            }
            _ => {
                if let Entry::Occupied(block) = open.entry(length)
                    && let Some(theirs) = block.get().theirs
                {
                    let longest = if is_content(block.remove().start..theirs) {
                        &mut longest_content
                    } else {
                        &mut longest
                    };
                    *longest = (*longest).max(Some(length));
                }
            }
        }
    }
    longest.or(longest_content)
}

/// Parse merged text into alternating context byte ranges and conflict block
/// byte ranges.
///
/// Parsing is intentionally conservative. If a marker block is malformed, all
/// consumed marker text is preserved as context and parsing continues.
/// `size` says which lines can be markers. Those of one text are all as long;
/// see `written_marker_length`.
pub fn parse_conflict_marker_ranges(
    text: &str,
    size: MarkerSize,
) -> Vec<ParsedConflictSegmentRanges> {
    parse_conflict_marker_ranges_bytes(text.as_bytes(), size)
}

/// The same for a merge whose versions are known. They can have conflicts of
/// their own, which Git marks with other lengths: those of a merge of several
/// merge bases, and those of a file whose name another one got. `is_content`
/// says whether a version has a block, going by its text above `theirs`.
///
/// Such blocks do not say how long the markers are. If they are as long, they
/// are among the conflicts all the same.
pub fn parse_conflict_marker_ranges_of_versions(
    text: &str,
    size: MarkerSize,
    is_content: impl Fn(&str) -> bool,
) -> Vec<ParsedConflictSegmentRanges> {
    let is_content = |block: Range<usize>| is_content(&text[block]);
    parse_ranges(text.as_bytes(), size, is_content)
}

/// The same ASCII marker grammar over original bytes, before text decoding.
pub fn parse_conflict_marker_ranges_bytes(
    text: &[u8],
    size: MarkerSize,
) -> Vec<ParsedConflictSegmentRanges> {
    parse_ranges(text, size, |_| false)
}

fn parse_ranges(
    text: &[u8],
    size: MarkerSize,
    is_content: impl Fn(Range<usize>) -> bool,
) -> Vec<ParsedConflictSegmentRanges> {
    // With no complete block, the first opener still marks where the
    // malformed text begins, as a segment of its own.
    let first_opener = || {
        let mut it = LineCursor::new(text);
        std::iter::from_fn(|| it.next()).find_map(|(_, line)| size.marker_in(line, b'<'))
    };
    let written = written_marker_length(text, size, is_content);
    let Some(length) = written.or_else(first_opener) else {
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![ParsedConflictSegmentRanges::Text(0..text.len())]
        };
    };
    let is_marker = |line: &[u8], marker: u8| size.marker_in(line, marker) == Some(length);
    let mut segments = Vec::new();
    let mut context_start = 0usize;
    let mut it = LineCursor::new(text);

    while let Some((line_range, line)) = it.next() {
        if !is_marker(line, b'<') {
            continue;
        }

        if context_start < line_range.start {
            segments.push(ParsedConflictSegmentRanges::Text(
                context_start..line_range.start,
            ));
        }

        let marker_start = line_range.start;
        let ours_start = line_range.end;
        let mut ours_end = ours_start;
        let mut separator_range: Option<Range<usize>> = None;
        let mut base_range: Option<Range<usize>> = None;

        while let Some((next_range, next_line)) = it.next() {
            if is_marker(next_line, b'=') {
                separator_range = Some(next_range.clone());
                ours_end = next_range.start;
                break;
            }

            if is_marker(next_line, b'|') {
                ours_end = next_range.start;
                let base_start = next_range.end;
                let mut base_end = base_start;

                while let Some((base_line_range, base_line)) = it.next() {
                    if is_marker(base_line, b'=') {
                        separator_range = Some(base_line_range.clone());
                        base_end = base_line_range.start;
                        break;
                    }
                    base_end = base_line_range.end;
                }

                base_range = Some(base_start..base_end);
                break;
            }

            ours_end = next_range.end;
        }

        let Some(separator_range) = separator_range else {
            context_start = marker_start;
            continue;
        };

        let theirs_start = separator_range.end;
        let mut theirs_end = theirs_start;
        let mut marker_end: Option<usize> = None;

        while let Some((theirs_line_range, theirs_line)) = it.next() {
            if is_marker(theirs_line, b'>') {
                marker_end = Some(theirs_line_range.end);
                theirs_end = theirs_line_range.start;
                break;
            }
            theirs_end = theirs_line_range.end;
        }

        let Some(marker_end) = marker_end else {
            context_start = marker_start;
            continue;
        };

        segments.push(ParsedConflictSegmentRanges::Conflict(
            ParsedConflictBlockRanges {
                marker_start,
                marker_end,
                base: base_range,
                ours: ours_start..ours_end,
                theirs: theirs_start..theirs_end,
            },
        ));
        context_start = marker_end;
    }

    if context_start < text.len() {
        segments.push(ParsedConflictSegmentRanges::Text(context_start..text.len()));
    }

    segments
}

/// Finds the first line that completes a conflict block, given the marker lines
/// of a text from top to bottom. Follows the same rules as
/// [`parse_conflict_marker_ranges`].
#[derive(Default)]
pub struct ConflictBlocks {
    /// The blocks that no marker closed yet, by how long theirs are: whether
    /// their sides are separated.
    open: rustc_hash::FxHashMap<usize, bool>,
}

impl ConflictBlocks {
    /// Whether a line with this `marker`, so many characters long, closes a
    /// block.
    pub fn is_closed_by(&mut self, marker: u8, length: usize) -> bool {
        match marker {
            // Deliberately does not reset a separated block: past the separator
            // the strict parser scans only for a closing marker, so an opener
            // nested in the `theirs` side is content, not the start of a block.
            b'<' => {
                self.open.entry(length).or_insert(false);
            }
            b'=' => {
                if let Some(is_separated) = self.open.get_mut(&length) {
                    *is_separated = true;
                }
            }
            b'>' => return self.open.get(&length) == Some(&true),
            _ => {}
        }
        false
    }
}

/// Whether `reader` yields a complete conflict block, following the same marker
/// rules as [`parse_conflict_marker_ranges`] but streaming, so the answer comes
/// as soon as the first block closes rather than after reading the whole file.
///
/// `budget_bytes` bounds the read, and with it the memory used: a file with no
/// line breaks in it is one `read_until` call, so the bound has to sit under the
/// reader rather than being checked between lines. Running out of budget having
/// already seen an opening marker answers `true`: for a file the caller already
/// knows git reports as conflicted, markers that do not close within the budget
/// cannot be taken as resolved.
pub fn reader_has_conflict_markers<R: std::io::BufRead>(
    reader: R,
    size: MarkerSize,
    budget_bytes: u64,
) -> std::io::Result<bool> {
    use std::io::BufRead as _;

    let mut reader = reader.take(budget_bytes);
    // Bytes, not `read_line`: the scan must not fail on a file that is not valid
    // UTF-8, and the markers are ASCII at the start of a line either way.
    let mut line = Vec::new();
    let mut blocks = ConflictBlocks::default();

    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            // Nothing left to read: either the end of the file, where a block
            // left open is malformed and the strict parser treats it as ordinary
            // text, or the budget running out, where an opener that never closed
            // cannot be called resolved.
            return Ok(!blocks.open.is_empty() && reader.limit() == 0);
        }
        if let Some(&marker) = line.first()
            && let Some(length) = size.marker_in(&line, marker)
            && blocks.is_closed_by(marker, length)
        {
            return Ok(true);
        }
    }
}

pub fn worktree_file_has_conflict_markers(
    path: &std::path::Path,
    size: MarkerSize,
) -> std::io::Result<bool> {
    const MAX_SCANNED_BYTES: u64 = 16 * 1024 * 1024;
    const BUFFER_BYTES: usize = 64 * 1024;
    match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Ok(false),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    let opened = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(std::io::Error::from);
    #[cfg(not(unix))]
    let opened = std::fs::File::open(path);
    let file = match opened {
        Ok(file) if file.metadata()?.is_file() => file,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    reader_has_conflict_markers(
        std::io::BufReader::with_capacity(BUFFER_BYTES, file),
        size,
        MAX_SCANNED_BYTES,
    )
}

/// Whether `text` still holds at least one complete conflict block, i.e. a merge
/// whose markers were never resolved — or were resolved by hand with the markers
/// left behind. Uses the same conservative parse as the conflict session, so a
/// malformed block reads as ordinary text rather than a false alarm.
///
/// For a text that no file and no `conflict-marker-size` is known of.
pub fn text_has_conflict_markers(text: &str) -> bool {
    parse_conflict_marker_ranges(text, MarkerSize::default())
        .iter()
        .any(|segment| matches!(segment, ParsedConflictSegmentRanges::Conflict(_)))
}

/// Base, ours and theirs of every conflict in `text`.
#[cfg(test)]
pub(super) fn conflicts_in(text: &str) -> Vec<(Option<&str>, &str, &str)> {
    conflicts_among(
        text,
        parse_conflict_marker_ranges(text, MarkerSize::default()),
    )
}

#[cfg(test)]
fn conflicts_among(
    text: &str,
    segments: Vec<ParsedConflictSegmentRanges>,
) -> Vec<(Option<&str>, &str, &str)> {
    let conflicts = segments.into_iter();
    conflicts
        .filter_map(|segment| match segment {
            ParsedConflictSegmentRanges::Text(_) => None,
            ParsedConflictSegmentRanges::Conflict(block) => Some((
                block.base.map(|base| &text[base]),
                &text[block.ours],
                &text[block.theirs],
            )),
        })
        .collect()
}

#[cfg(test)]
mod marker_detection_tests {
    use super::*;

    const BUDGET: u64 = 128 * 1024 * 1024;

    fn scan(text: &str) -> bool {
        scan_for(text, MarkerSize::default())
    }

    fn scan_for(text: &str, size: MarkerSize) -> bool {
        let reader = std::io::BufReader::new(text.as_bytes());
        reader_has_conflict_markers(reader, size, BUDGET).expect("scan")
    }

    #[test]
    fn streamed_scan_agrees_with_the_strict_parser() {
        for text in [
            "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nb\n",
            "a\nours\nb\n",
            "a\n<<<<<<< HEAD\nours\n",
            "a\n<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> other\n",
            // Merging a file that already had markers committed to it nests one
            // block inside another's `theirs` side. The strict parser reads the
            // inner opener as content and still closes the outer block, so a
            // scan that restarted on it would miss the whole thing.
            "<<<<<<< a\nours\n=======\ntheirs\n<<<<<<< c\nmore\n>>>>>>> d\n",
            // The same nesting on the `ours` side, which neither scan counts
            // until a separator shows up.
            "<<<<<<< a\n<<<<<<< c\nours\n",
            // A closing marker before any separator closes nothing.
            "<<<<<<< a\nours\n>>>>>>> b\n",
            // Marker lines are exactly as long as their opener.
            "<<<<<<< a\nx\n========\ny\n=======\nz\n>>>>>>> b\n",
            "<<<<<<<<<< decoration\ntext\n<<<<<<< a\nx\n=======\ny\n>>>>>>> b\n",
            "<<<<<<<<<< a\nx\n=======\ny\n>>>>>>> b\n",
            "<<<<<<<<<< a\nx\n==========\ny\n>>>>>>>>>> b\n",
            "<<< a\nx\n===\ny\n>>> b\n",
            "<<< a\nx\n====\ny\n>>> b\n",
        ] {
            assert_eq!(scan(text), text_has_conflict_markers(text), "{text:?}");
            for size in ["3", "4", "10"].map(MarkerSize::from_attribute) {
                let segments = parse_conflict_marker_ranges(text, size);
                assert_eq!(
                    scan_for(text, size),
                    !conflicts_among(text, segments).is_empty(),
                    "streamed and strict scans disagree on {text:?} with {size:?}"
                );
            }
        }
    }

    /// `conflict-marker-size=3` in `.gitattributes`: Git writes three.
    #[test]
    fn markers_can_be_shorter_than_usual() {
        let text = "<<< ours\na\n===\nb\n>>> theirs\n";
        let conflicts = |size: &str| {
            let segments = parse_conflict_marker_ranges(text, MarkerSize::from_attribute(size));
            conflicts_among(text, segments)
        };
        assert_eq!(conflicts("3"), [(None, "a\n", "b\n")]);
        for other in ["2", "4", "7"] {
            assert_eq!(conflicts(other), [], "{other}");
        }
    }

    /// `conflict-marker-size=32` is what a document about conflicts asks for.
    #[test]
    fn shorter_markers_than_those_of_the_file_are_text() {
        let example = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
        let size = MarkerSize::from_attribute("32");
        assert!(scan(example));
        assert!(!scan_for(example, size));
        let [open, separator, close] = ["<", "=", ">"].map(|marker| marker.repeat(32));
        let text = format!("{example}{open} ours\nx\n{separator}\ny\n{close} theirs\n");
        assert!(scan_for(&text, size));
        let segments = parse_conflict_marker_ranges(&text, size);
        assert_eq!(conflicts_among(&text, segments), [(None, "x\n", "y\n")]);
    }

    /// Git leaves the conflicts of a merge of merge bases in the base, and those
    /// of a renamed file in a side, with longer markers than its own.
    #[test]
    fn a_conflict_that_a_version_has_does_not_hide_the_one_around_it() {
        let within = "<<<<<<<<< one\nx\n=========\ny\n>>>>>>>>> two\n";
        let size = MarkerSize::default();
        let conflicts = |text| {
            let is_content = |block: &str| within.starts_with(block);
            let segments = parse_conflict_marker_ranges_of_versions(text, size, is_content);
            conflicts_among(text, segments)
        };
        let base = format!("<<<<<<< ours\na\n||||||| base\n{within}=======\nb\n>>>>>>> theirs\n");
        assert_eq!(conflicts(&base), [(Some(within), "a\n", "b\n")]);
        let side = format!("<<<<<<< ours\n{within}=======\nb\n>>>>>>> theirs\n");
        assert_eq!(conflicts(&side), [(None, within, "b\n")]);
        // It is there all the same without another one.
        assert_eq!(conflicts(within), [(None, "x\n", "y\n")]);
        // What only looks like it can be one that GitComet marked.
        let other = side.replacen("\nx\n", "\nz\n", 1);
        assert_eq!(conflicts(&other), [(None, "z\n", "y\n")]);
    }

    #[test]
    fn marker_lines_must_be_as_long_as_their_opener() {
        let text = "<<<<<<< a\nx\n========\ny\n=======\nz\n>>>>>>> b\n";
        assert_eq!(conflicts_in(text), [(None, "x\n========\ny\n", "z\n")]);
    }

    #[test]
    fn an_unclosed_longer_opener_does_not_hide_a_later_conflict() {
        let text = "<<<<<<<<<< decoration\ntext\n<<<<<<< a\nx\n=======\ny\n>>>>>>> b\n";
        assert_eq!(conflicts_in(text), [(None, "x\n", "y\n")]);
    }

    /// `conflict-marker-size=10` in `.gitattributes`: Git writes ten.
    #[test]
    fn a_configured_marker_size_is_read_from_the_markers() {
        let text = "<<<<<<<<<< ours\na\n=======\n==========\nb\n>>>>>>>>>> theirs\n";
        assert_eq!(conflicts_in(text), [(None, "a\n=======\n", "b\n")]);
    }

    #[test]
    fn streamed_scan_finds_a_block_spanning_a_large_file() {
        // The conflict of a generated file can span nearly all of it, which is
        // what sizing a file out of the scan used to miss.
        let mut text = String::from("<<<<<<< HEAD\n");
        for i in 0..200_000 {
            text.push_str(&format!("line {i}\n"));
        }
        text.push_str("=======\n");
        for i in 0..200_000 {
            text.push_str(&format!("other {i}\n"));
        }
        text.push_str(">>>>>>> feature\n");
        assert!(text.len() > 4 * 1024 * 1024, "fixture should be multi-MB");
        assert!(scan(&text));
    }

    /// A minified file is a single enormous line, so a budget only checked
    /// between lines would not bound the read at all.
    #[test]
    fn streamed_scan_budget_bounds_a_file_with_no_line_breaks() {
        let mut text = String::from("<<<<<<< HEAD");
        text.push_str(&"x".repeat(4 * 1024 * 1024));

        let mut reader = CountingReader {
            inner: std::io::Cursor::new(text.as_bytes()),
            read: 0,
        };
        // An opener with nothing after it to close it: the caller is warned.
        const BUDGET_BYTES: u64 = 4096;
        const BUFFER_BYTES: usize = 1024;
        assert!(
            reader_has_conflict_markers(
                std::io::BufReader::with_capacity(BUFFER_BYTES, &mut reader),
                MarkerSize::default(),
                BUDGET_BYTES,
            )
            .expect("scan")
        );
        // Bounded by the budget (plus whatever the last buffer refill overshot
        // by), not by the 4MB behind it.
        assert!(
            reader.read <= BUDGET_BYTES as usize + BUFFER_BYTES,
            "the budget must bound the read itself, not just the line count: read {}",
            reader.read
        );
    }

    struct CountingReader<R> {
        inner: R,
        read: usize,
    }

    impl<R: std::io::Read> std::io::Read for CountingReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n;
            Ok(n)
        }
    }

    #[test]
    fn streamed_scan_warns_when_the_budget_runs_out_after_an_opener() {
        let scan = |text: &str, budget| {
            let reader = std::io::BufReader::new(text.as_bytes());
            reader_has_conflict_markers(reader, MarkerSize::default(), budget).expect("scan")
        };
        // Too small to reach a closing marker: an open block cannot be called
        // resolved, so the caller is warned.
        assert!(scan("<<<<<<< HEAD\nours\nmore\n", 16));
        // Nothing seen at all within the budget stays quiet.
        assert!(!scan("plain text\n", 4));
    }

    #[test]
    fn detects_a_complete_conflict_block() {
        assert!(text_has_conflict_markers(
            "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nb\n"
        ));
    }

    #[test]
    fn ignores_resolved_text() {
        assert!(!text_has_conflict_markers("a\nours\nb\n"));
    }

    #[test]
    fn ignores_a_lone_opener() {
        // The parser keeps malformed marker text as context, so an unterminated
        // block must not raise a false alarm.
        assert!(!text_has_conflict_markers("a\n<<<<<<< HEAD\nours\n"));
    }
}

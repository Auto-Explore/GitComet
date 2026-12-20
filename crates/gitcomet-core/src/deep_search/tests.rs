// Match ranges are slices of ranges; one match is a one-element slice.
#![allow(clippy::single_range_in_vec_init)]

use super::*;

fn options(match_case: bool, whole_word: bool, regex: bool) -> TextSearchOptions {
    TextSearchOptions {
        match_case,
        whole_word,
        regex,
    }
}

fn lines(
    query: &str,
    opts: TextSearchOptions,
    buffer: &str,
) -> Vec<(u32, String, Vec<Range<usize>>)> {
    let matcher = ByteSearchMatcher::new(query, opts).unwrap();
    let mut out = Vec::new();
    scan_lines(&matcher, buffer.as_bytes(), 1, |scan| {
        out.push((
            scan.line,
            String::from_utf8_lossy(scan.text).into_owned(),
            scan.matches.to_vec(),
        ));
    });
    out
}

#[test]
fn literal_case_sensitive_finds_every_line_with_line_numbers() {
    let found = lines(
        "foo",
        options(true, false, false),
        "a foo\nbar\nfoo foo\nFOO\n",
    );
    assert_eq!(
        found,
        vec![
            (1, "a foo".into(), vec![2..5]),
            (3, "foo foo".into(), vec![0..3, 4..7]),
        ]
    );
}

#[test]
fn case_insensitive_literal_folds_unicode() {
    let found = lines(
        "straße",
        options(false, false, false),
        "STRASSE\nStraße\nSTRAẞE\n",
    );
    assert_eq!(
        found.iter().map(|hit| hit.0).collect::<Vec<_>>(),
        vec![2, 3]
    );
}

#[test]
fn whole_word_requires_boundaries_only_where_the_query_has_word_edges() {
    let found = lines(
        "foo",
        options(true, true, false),
        "foo_bar\nfoo bar\nxfoo\n(foo)\n",
    );
    assert_eq!(
        found.iter().map(|hit| hit.0).collect::<Vec<_>>(),
        vec![2, 4]
    );
    let found = lines("-x", options(true, true, false), "a-x\n-xy\n");
    assert_eq!(found.iter().map(|hit| hit.0).collect::<Vec<_>>(), vec![1]);
}

#[test]
fn regex_matches_never_span_lines_and_anchor_per_line() {
    let found = lines(r"a\s+b", options(true, false, true), "a\nb\na  b\n");
    assert_eq!(found, vec![(3, "a  b".into(), vec![0..4])]);
    let found = lines(r"^b", options(true, false, true), "ab\nb\n");
    assert_eq!(found.iter().map(|hit| hit.0).collect::<Vec<_>>(), vec![2]);
}

#[test]
fn empty_regex_matches_are_skipped() {
    let found = lines(r"x*", options(true, false, true), "ab\nxx\n");
    assert_eq!(found, vec![(2, "xx".into(), vec![0..2])]);
}

#[test]
fn invalid_regex_and_empty_query_report_errors() {
    assert!(ByteSearchMatcher::new("(", options(true, false, true)).is_err());
    assert!(ByteSearchMatcher::new("", TextSearchOptions::default()).is_err());
}

#[test]
fn carriage_returns_are_not_part_of_the_line() {
    let found = lines("b", options(true, false, false), "a\r\nab\r\n");
    assert_eq!(found, vec![(2, "ab".into(), vec![1..2])]);
}

#[test]
fn line_counting_continues_from_the_first_line_and_reports_progress() {
    let matcher = ByteSearchMatcher::new("x", options(true, false, false)).unwrap();
    let mut seen = Vec::new();
    let (breaks, counted_to) =
        scan_lines(&matcher, b"a\nb\nx\nc\n", 10, |scan| seen.push(scan.line));
    assert_eq!(seen, vec![12]);
    assert_eq!(breaks, 2);
    assert_eq!(counted_to, 4);
}

#[test]
fn snippets_drop_indentation_and_cut_long_lines_around_the_match() {
    let mut chunk = DeepSearchChunk::default();
    let worktree: Arc<Path> = Arc::from(Path::new("/repo"));
    chunk.begin_group(
        DeepSearchSource::Content,
        &worktree,
        Some("a.txt".into()),
        None,
    );
    chunk.push_hit(4, None, b"    let foo = 1;", &[8..11]);
    let long = format!("{}needle{}", "x".repeat(1000), "y".repeat(1000));
    chunk.push_hit(5, None, long.as_bytes(), &[1000..1006]);
    chunk.end_group();

    let first = &chunk.hits[0];
    assert_eq!(chunk.snippet(first), "let foo = 1;");
    assert_eq!(chunk.match_ranges(first), &[4..7]);
    assert_eq!(first.column, 9);

    let second = &chunk.hits[1];
    let snippet = chunk.snippet(second);
    assert_eq!(snippet.len(), SNIPPET_MAX_BYTES);
    let range = chunk.match_ranges(second)[0].clone();
    assert_eq!(&snippet[range.start as usize..range.end as usize], "needle");
    assert_eq!(chunk.groups[0].hits, 0..2);
}

#[test]
fn snippet_windows_land_on_character_boundaries() {
    let mut chunk = DeepSearchChunk::default();
    let worktree: Arc<Path> = Arc::from(Path::new("/repo"));
    chunk.begin_group(DeepSearchSource::Content, &worktree, None, None);
    let line = format!("{}needle{}", "é".repeat(400), "ö".repeat(400));
    let start = "é".repeat(400).len();
    chunk.push_hit(1, None, line.as_bytes(), &[start..start + 6]);
    let snippet = chunk.snippet(&chunk.hits[0]);
    assert!(!snippet.contains('\u{FFFD}'));
    assert!(snippet.contains("needle"));
}

#[test]
fn empty_groups_are_dropped_and_chunks_append_with_rebased_offsets() {
    let worktree: Arc<Path> = Arc::from(Path::new("/repo"));
    let mut a = DeepSearchChunk::default();
    a.begin_group(DeepSearchSource::Content, &worktree, Some("a".into()), None);
    a.push_hit(1, None, b"foo", &[0..3]);
    a.end_group();
    a.begin_group(
        DeepSearchSource::Content,
        &worktree,
        Some("empty".into()),
        None,
    );
    a.end_group();
    assert_eq!(a.groups.len(), 1);

    let mut b = DeepSearchChunk::default();
    b.begin_group(DeepSearchSource::Content, &worktree, Some("b".into()), None);
    b.push_hit(2, None, b"xx foo", &[3..6]);
    b.end_group();

    a.append(b);
    assert_eq!(a.groups[1].hits, 1..2);
    let hit = &a.hits[1];
    assert_eq!(a.snippet(hit), "xx foo");
    assert_eq!(a.match_ranges(hit), &[3..6]);
}

#[test]
fn path_filters_match_names_directories_and_anchored_paths() {
    let filter = PathFilter::new(&["*.rs".into()], &["target".into()]).unwrap();
    assert!(filter.matches("src/main.rs"));
    assert!(filter.matches("main.rs"));
    assert!(!filter.matches("src/main.c"));
    assert!(!filter.matches("target/debug/build.rs"));
    assert!(!filter.matches("crates/x/target/a.rs"));

    let filter = PathFilter::new(&["src/**/*.rs".into()], &[]).unwrap();
    assert!(filter.matches("src/a/b.rs"));
    assert!(!filter.matches("tests/a.rs"));

    let filter = PathFilter::new(&["docs/".into()], &[]).unwrap();
    assert!(filter.matches("docs/a.md"));
    assert!(!filter.matches("src/docs.rs"));

    assert!(PathFilter::new(&["a[".into()], &[]).is_err());
    assert!(PathFilter::new(&[], &[]).unwrap().is_empty());
}

#[test]
fn refinement_requires_an_extended_literal_with_the_same_scope() {
    let previous = DeepSearchQuery {
        text: "foo".into(),
        ..Default::default()
    };
    let longer = DeepSearchQuery {
        text: "Foo_bar".into(),
        ..Default::default()
    };
    assert!(longer.refines(&previous));
    assert!(!previous.refines(&longer));

    let regex = DeepSearchQuery {
        text: "foo.".into(),
        options: options(false, false, true),
        ..Default::default()
    };
    assert!(!regex.refines(&previous));

    let other_scope = DeepSearchQuery {
        text: "foobar".into(),
        include_ignored: true,
        ..Default::default()
    };
    assert!(!other_scope.refines(&previous));

    let whole_word = |text: &str| DeepSearchQuery {
        text: text.into(),
        options: options(false, true, false),
        ..Default::default()
    };
    assert!(!whole_word("foo_bar").refines(&whole_word("foo")));
}

#[test]
fn candidates_collect_files_and_commits_from_results() {
    let worktree: Arc<Path> = Arc::from(Path::new("/repo"));
    let commit = DeepSearchCommit {
        id: CommitId("abc".into()),
        summary: "s".into(),
        author: "a".into(),
        time: SystemTime::UNIX_EPOCH,
    };
    let mut chunk = DeepSearchChunk::default();
    chunk.begin_group(DeepSearchSource::Content, &worktree, Some("a".into()), None);
    chunk.push_hit(1, None, b"x", &[0..1]);
    chunk.begin_group(
        DeepSearchSource::Message,
        &worktree,
        None,
        Some(commit.clone()),
    );
    chunk.push_hit(1, None, b"x", &[0..1]);
    chunk.begin_group(
        DeepSearchSource::Change,
        &worktree,
        Some("b".into()),
        Some(commit),
    );
    chunk.push_hit(1, Some(DeepSearchChangeSide::Added), b"x", &[0..1]);
    let candidates = DeepSearchCandidates::from_chunks([&chunk]);
    assert!(
        candidates
            .files
            .contains(&(worktree.clone(), PathBuf::from("a")))
    );
    assert!(candidates.messages.contains(&CommitId("abc".into())));
    assert!(candidates.changes.contains(&CommitId("abc".into())));
}

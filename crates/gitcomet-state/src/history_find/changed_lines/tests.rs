use super::*;
use gitcomet_core::domain::LogScope;
use gitcomet_core::history_find::HistoryFindTarget;
use gitcomet_core::history_index::HistoryIndexBuilder;
use gitcomet_core::services::HistorySnapshot;
use gitcomet_core::text_search::TextSearchOptions;

/// Commit ids are numbers; the line a commit changed depends on its id.
fn line(id: usize) -> &'static str {
    match id {
        id if id.is_multiple_of(10) => "fix typo",
        id if id.is_multiple_of(5) => "fix",
        _ => "feature",
    }
}

fn index(ids: impl IntoIterator<Item = usize>) -> HistoryIndexHandle {
    let snapshot = HistorySnapshot("changed-lines".into());
    let mut builder = HistoryIndexBuilder::new(snapshot, LogScope::AllBranches, 20).unwrap();
    for id in ids {
        let id = gitcomet_core::hex::decode(&format!("{id:040x}")).unwrap();
        builder.push(&id, [], false).unwrap();
    }
    builder.finish(&CancellationToken::new()).unwrap()
}

fn answer(matched: bool) -> ChangedLineMatch {
    if matched {
        ChangedLineMatch::Match
    } else {
        ChangedLineMatch::NoMatch
    }
}

fn query(text: &str) -> HistoryFindQuery {
    query_with(text, TextSearchOptions::default())
}

fn query_with(text: &str, options: TextSearchOptions) -> HistoryFindQuery {
    HistoryFindQuery::new(text, options)
        .unwrap()
        .with_target(HistoryFindTarget::ChangedLines)
}

/// Searches, cancelling after `stop_after` commits. Returns the matching ids
/// and how many commits were read.
fn search_until(
    cache: &mut ChangedLinesCache,
    index: &HistoryIndexHandle,
    query: &HistoryFindQuery,
    stop_after: Option<usize>,
) -> (Vec<usize>, usize) {
    let projection = HistoryProjection::new(index.clone(), Vec::new());
    let (mut read, mut found, mut frontier, mut done) = (0, Vec::new(), 0, false);
    let result = cache.search(
        &projection,
        query,
        &CancellationToken::new(),
        |commit, _| {
            if Some(read) == stop_after {
                return Err(Error::new(ErrorKind::Cancelled));
            }
            read += 1;
            let id = usize::from_str_radix(commit.as_ref(), 16).unwrap();
            Ok(answer(query.matcher().is_match(line(id))))
        },
        |chunk| {
            assert!(!done && chunk.searched_to >= frontier);
            (done, frontier) = (chunk.done, chunk.searched_to);
            found.extend(chunk.matches.iter().map(|&row| {
                let id = index.commit_id(row as usize).unwrap();
                usize::from_str_radix(id.as_ref(), 16).unwrap()
            }));
        },
    );
    assert_eq!(
        (result.is_ok(), done),
        (stop_after.is_none(), result.is_ok())
    );
    if done {
        assert_eq!(frontier, index.len());
    }
    (found, read)
}

fn search(cache: &mut ChangedLinesCache, index: &HistoryIndexHandle, text: &str) -> usize {
    let (found, read) = search_until(cache, index, &query(text), None);
    let expected: Vec<usize> = (0..index.len())
        .map(|row| usize::from_str_radix(index.commit_id(row).unwrap().as_ref(), 16).unwrap())
        .filter(|&id| line(id).contains(text))
        .collect();
    assert_eq!(found, expected, "{text}");
    read
}

#[test]
fn a_refinement_reads_only_the_matches_before_it() {
    let (index, mut cache) = (index(1..=100), ChangedLinesCache::default());
    assert_eq!(search(&mut cache, &index, "fix"), 100);
    assert_eq!(search(&mut cache, &index, "fix"), 0);
    assert_eq!(search(&mut cache, &index, "fix t"), 20);
    // No refinement of it.
    assert_eq!(search(&mut cache, &index, "feat"), 100);
}

#[test]
fn new_commits_are_the_only_ones_read_over_a_finished_search() {
    let mut cache = ChangedLinesCache::default();
    let old = index(1..=100);
    search(&mut cache, &old, "fix");
    let weak = Arc::downgrade(&old);
    drop(old);
    // Two new commits, one below old ones, and one that is gone.
    let next = index([105].into_iter().chain(1..=50).chain([106]).chain(52..=100));
    assert_eq!(search(&mut cache, &next, "fix"), 2);
    assert_eq!(search(&mut cache, &next, "fix t"), 21);
    assert!(weak.upgrade().is_none(), "only the current index is kept");
}

#[test]
fn an_interrupted_search_goes_on_where_it_was() {
    let (old, mut cache) = (index(1..=100), ChangedLinesCache::default());
    let (_, read) = search_until(&mut cache, &old, &query("fix"), Some(40));
    assert_eq!(read, 40);
    let (_, read) = search_until(&mut cache, &old, &query("fix"), Some(25));
    assert_eq!(read, 25);

    // Over a replaced index too: the new commit and the 35 left.
    let next = index([105].into_iter().chain(1..=100));
    let mut same = ChangedLinesCache::default();
    std::mem::swap(&mut same, &mut cache);
    assert_eq!(search(&mut same, &next, "fix"), 36);
    assert_eq!(search(&mut same, &next, "fix"), 0);
}

#[test]
fn an_interrupted_refinement_keeps_what_it_did_not_reach() {
    let (index, mut cache) = (index(1..=100), ChangedLinesCache::default());
    // 65 commits searched, 13 of them matches.
    search_until(&mut cache, &index, &query("fix"), Some(65));
    let (found, _) = search_until(&mut cache, &index, &query("fix t"), Some(4));
    assert_eq!(found, [10, 20]);
    // The 9 matches it did not reach and the 35 never searched.
    assert_eq!(search(&mut cache, &index, "fix t"), 44);
}

#[test]
fn cancelling_never_costs_a_finished_answer() {
    let (index, mut cache) = (index(1..=100), ChangedLinesCache::default());
    search(&mut cache, &index, "fix");
    let cased = TextSearchOptions {
        match_case: true,
        ..Default::default()
    };
    search_until(&mut cache, &index, &query_with("fix", cased), Some(10));
    assert_eq!(search(&mut cache, &index, "fix"), 0);
}

/// A fetched commit whose contents are missing fails the search at once.
#[test]
fn a_failed_search_still_reports_the_matches_known_before() {
    let mut cache = ChangedLinesCache::default();
    search(&mut cache, &index(1..=100), "fix");
    let next = index([105].into_iter().chain(1..=100));
    let mut reports = Vec::new();
    let result = cache.search(
        &HistoryProjection::new(next, Vec::new()),
        &query("fix"),
        &CancellationToken::new(),
        |_, _| Err(Error::new(ErrorKind::MissingObject)),
        |chunk| reports.push((chunk.matches.len(), chunk.searched_to, chunk.done)),
    );
    assert!(matches!(
        result.unwrap_err().kind(),
        ErrorKind::MissingObject
    ));
    assert_eq!(reports, [(0, 0, false), (20, 0, false)]);
}

/// A deepened clone has the parent it lacked.
#[test]
fn a_commit_with_nothing_to_compare_is_read_again() {
    let mut cache = ChangedLinesCache::default();
    let mut read = |ids: std::ops::RangeInclusive<usize>, boundary: usize, stop_at: usize| {
        let (mut read, mut found) = (Vec::new(), 0);
        let _ = cache.search(
            &HistoryProjection::new(index(ids), Vec::new()),
            &query("fix"),
            &CancellationToken::new(),
            |commit, _| {
                let id = usize::from_str_radix(commit.as_ref(), 16).unwrap();
                if id == stop_at {
                    return Err(Error::new(ErrorKind::Cancelled));
                }
                read.push(id);
                Ok(if id == boundary {
                    ChangedLineMatch::NothingToCompare
                } else {
                    answer(line(id) != "feature")
                })
            },
            |chunk| found += chunk.matches.len(),
        );
        (read, found)
    };
    assert_eq!(read(1..=10, 10, 0).1, 1);
    assert_eq!(read(1..=12, 12, 0), (vec![10, 11, 12], 2));
    // Also when a search stops past it.
    assert_eq!(read(1..=15, 12, 14).0, [12, 13]);
    assert_eq!(read(1..=15, 0, 0), (vec![12, 14, 15], 3));
}

#[test]
fn a_stash_is_compared_with_its_first_parent_only() {
    let snapshot = HistorySnapshot("changed-lines-stash".into());
    let mut builder = HistoryIndexBuilder::new(snapshot, LogScope::AllBranches, 20).unwrap();
    builder.push(&[1; 20], [], true).unwrap();
    builder.push(&[2; 20], [], false).unwrap();
    let index = builder.finish(&CancellationToken::new()).unwrap();
    let mut compared = Vec::new();
    ChangedLinesCache::default()
        .search(
            &HistoryProjection::new(index, Vec::new()),
            &query("fix"),
            &CancellationToken::new(),
            |_, compare| {
                compared.push(compare);
                Ok(ChangedLineMatch::NoMatch)
            },
            |_| {},
        )
        .unwrap();
    assert_eq!(
        compared,
        [ParentComparison::FirstParent, ParentComparison::EveryParent]
    );
}

/// Reading a commit can take long, and the bar shows how far the search is.
#[test]
fn progress_is_reported_without_a_match_and_counts_shown_rows() {
    let index = index(1..=4);
    // Row 1 is a hidden stash helper.
    let projection = HistoryProjection::new(index, vec![1]);
    let mut reports = Vec::new();
    let mut cache = ChangedLinesCache {
        report_interval: Duration::ZERO,
        ..Default::default()
    };
    cache
        .search(
            &projection,
            &query("absent"),
            &CancellationToken::new(),
            |_, _| Ok(ChangedLineMatch::NoMatch),
            |chunk| reports.push((chunk.matches.len(), chunk.searched_to, chunk.done)),
        )
        .unwrap();
    assert_eq!(
        reports,
        [
            (0, 1, false),
            (0, 1, false),
            (0, 2, false),
            (0, 3, false),
            (0, 3, true),
        ]
    );
}

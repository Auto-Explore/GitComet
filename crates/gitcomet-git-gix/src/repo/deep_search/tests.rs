use crate::test_support::{git_success, init_test_repo, open_repo, write_file};
use gitcomet_core::deep_search::{
    DeepSearchCandidates, DeepSearchChangeSide, DeepSearchChunk, DeepSearchEvent, DeepSearchQuery,
    DeepSearchReach, DeepSearchRequest, DeepSearchSource, DeepSearchSources,
};
use gitcomet_core::services::CancellationToken;
use std::path::Path;
use std::sync::Arc;

fn commit_file(workdir: &Path, path: &str, contents: &str, message: &str) {
    write_file(workdir, path, contents);
    git_success(workdir, &["add", path]);
    git_success(workdir, &["commit", "-m", message]);
}

fn sources(paths: bool, contents: bool, messages: bool, changes: bool) -> DeepSearchSources {
    DeepSearchSources {
        paths,
        contents,
        messages,
        changes,
    }
}

/// One found line, flattened for assertions.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    source: DeepSearchSource,
    path: Option<String>,
    commit: Option<String>,
    line: u32,
    side: Option<DeepSearchChangeSide>,
    snippet: String,
}

struct Outcome {
    found: Vec<Found>,
    chunks: Vec<DeepSearchChunk>,
    done: Vec<DeepSearchSource>,
    warnings: Vec<String>,
}

fn search(workdir: &Path, request: DeepSearchRequest) -> Outcome {
    let repo = open_repo(workdir);
    let mut chunks = Vec::new();
    let mut done = Vec::new();
    let mut warnings = Vec::new();
    repo.deep_search_impl(
        &request,
        &CancellationToken::new(),
        &mut |event| match event {
            DeepSearchEvent::Chunk(chunk) => chunks.push(chunk),
            DeepSearchEvent::SourceDone(source) => done.push(source),
            DeepSearchEvent::Warning(message) => warnings.push(message),
            DeepSearchEvent::Progress(_) => {}
        },
    )
    .unwrap();
    let mut found = Vec::new();
    for chunk in &chunks {
        for group in &chunk.groups {
            for hit in chunk.group_hits(group) {
                found.push(Found {
                    source: group.source,
                    path: group
                        .path
                        .as_ref()
                        .map(|path| path.to_string_lossy().replace('\\', "/")),
                    commit: group
                        .commit
                        .as_ref()
                        .map(|commit| commit.summary.to_string()),
                    line: hit.line,
                    side: hit.side,
                    snippet: chunk.snippet(hit).to_owned(),
                });
            }
        }
    }
    Outcome {
        found,
        chunks,
        done,
        warnings,
    }
}

fn query(text: &str, sources: DeepSearchSources) -> DeepSearchRequest {
    DeepSearchRequest {
        query: DeepSearchQuery {
            text: text.into(),
            sources,
            ..Default::default()
        },
        within: None,
    }
}

#[test]
fn paths_and_contents_cover_tracked_and_untracked_files_but_not_ignored_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, ".gitignore", "build/\n", "ignore");
    commit_file(
        workdir,
        "src/needle.rs",
        "fn main() {}\nlet needle = 1;\n",
        "add",
    );
    write_file(workdir, "notes.txt", "a\nb\nneedle here\n");
    write_file(workdir, "build/out.txt", "needle\n");

    let outcome = search(workdir, query("needle", sources(true, true, false, false)));
    let summary: Vec<_> = outcome
        .found
        .iter()
        .map(|found| (found.source, found.path.clone().unwrap(), found.line))
        .collect();
    assert_eq!(
        summary,
        vec![
            (DeepSearchSource::Path, "src/needle.rs".into(), 0),
            (DeepSearchSource::Content, "notes.txt".into(), 3),
            (DeepSearchSource::Content, "src/needle.rs".into(), 2),
        ]
    );
    assert_eq!(outcome.found[2].snippet, "let needle = 1;");
    assert_eq!(
        outcome.done,
        vec![DeepSearchSource::Path, DeepSearchSource::Content]
    );
}

#[test]
fn scope_switches_include_ignored_and_exclude_untracked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, ".gitignore", "build/\n", "ignore");
    commit_file(workdir, "tracked.txt", "needle\n", "add");
    write_file(workdir, "untracked.txt", "needle\n");
    write_file(workdir, "build/out.txt", "needle\n");

    let mut request = query("needle", sources(false, true, false, false));
    request.query.include_ignored = true;
    request.query.include_untracked = false;
    let paths: Vec<_> = search(workdir, request)
        .found
        .into_iter()
        .map(|found| found.path.unwrap())
        .collect();
    assert_eq!(paths, vec!["build/out.txt", "tracked.txt"]);
}

#[test]
fn include_and_exclude_patterns_filter_files() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "src/a.rs", "needle\n", "a");
    commit_file(workdir, "src/b.c", "needle\n", "b");
    commit_file(workdir, "vendor/c.rs", "needle\n", "c");

    let mut request = query("needle", sources(false, true, false, false));
    request.query.include = vec!["*.rs".into()];
    request.query.exclude = vec!["vendor".into()];
    let paths: Vec<_> = search(workdir, request)
        .found
        .into_iter()
        .map(|found| found.path.unwrap())
        .collect();
    assert_eq!(paths, vec!["src/a.rs"]);
}

#[test]
fn binary_files_are_skipped_and_utf16_files_are_searched() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "seed.txt", "seed\n", "seed");
    std::fs::write(workdir.join("blob.bin"), b"needle\0\x01\x02").unwrap();
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in "first\r\nthe needle\r\n".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(workdir.join("wide.txt"), utf16).unwrap();

    let found = search(workdir, query("needle", sources(false, true, false, false))).found;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path.as_deref(), Some("wide.txt"));
    assert_eq!(found[0].line, 2);
    assert_eq!(found[0].snippet, "the needle");
}

#[test]
fn large_files_are_scanned_in_blocks_with_exact_line_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "seed.txt", "seed\n", "seed");
    // Past one read block, with matches on both sides of the boundary.
    let line = "x".repeat(99) + "\n";
    let lines_per_block = (super::files::READ_BLOCK_BYTES_FOR_TESTS / line.len()) + 10;
    let mut text = String::with_capacity((lines_per_block * 2 + 4) * line.len());
    text.push_str("needle first\n");
    for _ in 0..lines_per_block {
        text.push_str(&line);
    }
    text.push_str("needle middle\n");
    for _ in 0..lines_per_block {
        text.push_str(&line);
    }
    text.push_str("needle last");
    std::fs::write(workdir.join("big.txt"), &text).unwrap();

    let lines: Vec<_> = search(workdir, query("needle", sources(false, true, false, false)))
        .found
        .into_iter()
        .map(|found| (found.line, found.snippet))
        .collect();
    let middle = 2 + lines_per_block as u32;
    assert_eq!(
        lines,
        vec![
            (1, "needle first".into()),
            (middle, "needle middle".into()),
            (middle + 1 + lines_per_block as u32, "needle last".into()),
        ]
    );
}

#[test]
fn commit_messages_match_bodies_and_report_message_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "a\n", "first commit");
    write_file(workdir, "a.txt", "b\n");
    git_success(workdir, &["add", "a.txt"]);
    git_success(
        workdir,
        &[
            "commit",
            "-m",
            "Second commit",
            "-m",
            "Explains the needle.",
        ],
    );

    let found = search(workdir, query("needle", sources(false, false, true, false))).found;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source, DeepSearchSource::Message);
    assert_eq!(found[0].commit.as_deref(), Some("Second commit"));
    assert_eq!(found[0].line, 3);
    assert_eq!(found[0].snippet, "Explains the needle.");
}

#[test]
fn commit_changes_report_added_and_removed_lines_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "one\ntwo\n", "base");
    commit_file(workdir, "a.txt", "one\nneedle\ntwo\n", "add needle");
    commit_file(workdir, "a.txt", "one\ntwo\n", "remove needle");
    commit_file(workdir, "b.txt", "unrelated\n", "unrelated");

    let found: Vec<_> = search(workdir, query("needle", sources(false, false, false, true)))
        .found
        .into_iter()
        .map(|found| {
            (
                found.commit.unwrap(),
                found.path.unwrap(),
                found.line,
                found.side,
            )
        })
        .collect();
    assert_eq!(
        found,
        vec![
            (
                "remove needle".into(),
                "a.txt".into(),
                2,
                Some(DeepSearchChangeSide::Removed)
            ),
            (
                "add needle".into(),
                "a.txt".into(),
                2,
                Some(DeepSearchChangeSide::Added)
            ),
        ]
    );
}

fn changed(workdir: &Path, text: &str) -> Vec<(String, u32, Option<DeepSearchChangeSide>, String)> {
    search(workdir, query(text, sources(false, false, false, true)))
        .found
        .into_iter()
        .map(|found| (found.commit.unwrap(), found.line, found.side, found.snippet))
        .collect()
}

#[test]
fn commit_changes_skip_matching_lines_a_commit_left_alone_or_only_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "needle one\nplain\n", "base");
    // Both sides match, but the matching line is untouched.
    commit_file(
        workdir,
        "a.txt",
        "needle one\nplain edited\n",
        "edit elsewhere",
    );
    // The matching line moves down without changing.
    commit_file(workdir, "a.txt", "plain edited\nneedle one\n", "move");
    // One matching line changes, another is added.
    commit_file(
        workdir,
        "a.txt",
        "plain edited\nneedle two\nneedle three\n",
        "rewrite",
    );

    let side = |side| Some(side);
    assert_eq!(
        changed(workdir, "needle"),
        vec![
            (
                "rewrite".into(),
                2,
                side(DeepSearchChangeSide::Removed),
                "needle one".into()
            ),
            (
                "rewrite".into(),
                2,
                side(DeepSearchChangeSide::Added),
                "needle two".into()
            ),
            (
                "rewrite".into(),
                3,
                side(DeepSearchChangeSide::Added),
                "needle three".into()
            ),
            (
                "base".into(),
                1,
                side(DeepSearchChangeSide::Added),
                "needle one".into()
            ),
        ]
    );
}

#[test]
fn commit_changes_diff_a_matching_line_whose_copies_changed_in_number() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "a\nneedle\nb\nc\n", "base");
    // A second copy of the same matching line: only the new copy changed.
    commit_file(workdir, "a.txt", "a\nneedle\nb\nneedle\nc\n", "copy");

    let found = changed(workdir, "needle");
    assert_eq!(
        found[0],
        (
            "copy".into(),
            4,
            Some(DeepSearchChangeSide::Added),
            "needle".into()
        )
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[1].0, "base");
}

#[test]
fn commit_changes_cover_root_commits_and_deleted_files() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "x\nneedle\n", "root");
    git_success(workdir, &["rm", "a.txt"]);
    git_success(workdir, &["commit", "-m", "delete"]);

    let found: Vec<_> = search(workdir, query("needle", sources(false, false, false, true)))
        .found
        .into_iter()
        .map(|found| (found.commit.unwrap(), found.line, found.side))
        .collect();
    assert_eq!(
        found,
        vec![
            ("delete".into(), 2, Some(DeepSearchChangeSide::Removed)),
            ("root".into(), 2, Some(DeepSearchChangeSide::Added)),
        ]
    );
}

#[test]
fn all_branches_reach_commits_head_cannot() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "a\n", "base");
    git_success(workdir, &["checkout", "-b", "side"]);
    commit_file(workdir, "b.txt", "b\n", "side needle");
    git_success(workdir, &["checkout", "-"]);

    let request = query("needle", sources(false, false, true, false));
    assert!(search(workdir, request.clone()).found.is_empty());
    let mut all = request;
    all.query.all_branches = true;
    assert_eq!(search(workdir, all).found.len(), 1);
}

#[test]
fn all_worktrees_reach_searches_linked_checkouts() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path().join("main");
    std::fs::create_dir(&workdir).unwrap();
    init_test_repo(&workdir);
    commit_file(&workdir, "a.txt", "a\n", "base");
    let linked = tmp.path().join("linked");
    git_success(
        &workdir,
        &["worktree", "add", "-b", "feature", linked.to_str().unwrap()],
    );
    write_file(&linked, "only-here.txt", "needle\n");

    let request = query("needle", sources(false, true, false, false));
    assert!(search(&workdir, request.clone()).found.is_empty());
    let mut all = request;
    all.query.reach = DeepSearchReach::AllWorktrees;
    let outcome = search(&workdir, all);
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
    assert_eq!(outcome.found.len(), 1);
    let group = &outcome.chunks[0].groups[0];
    assert_eq!(
        std::fs::canonicalize(&*group.worktree).unwrap(),
        std::fs::canonicalize(&linked).unwrap()
    );
}

#[test]
fn refinement_only_reads_previous_candidates() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "needle\n", "a");
    commit_file(workdir, "b.txt", "needles\n", "b");

    let first = search(workdir, query("needle", sources(false, true, false, false)));
    assert_eq!(first.found.len(), 2);
    let mut candidates = DeepSearchCandidates::from_chunks(&first.chunks);
    // Prove the search consults the candidates: drop one of them.
    let root: Arc<Path> = first.chunks[0].groups[0].worktree.clone();
    candidates.files.remove(&(root, "b.txt".into()));
    let mut refined = query("needles", sources(false, true, false, false));
    refined.within = Some(Arc::new(candidates));
    assert!(search(workdir, refined).found.is_empty());
}

#[test]
fn regex_and_case_options_apply_to_every_source() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "Readme.md", "Version 12\n", "Bump to v12");

    let mut request = query(r"v(ersion)? ?\d+", sources(true, true, true, true));
    request.query.options.regex = true;
    let sources_found: Vec<_> = search(workdir, request.clone())
        .found
        .into_iter()
        .map(|found| found.source)
        .collect();
    assert_eq!(
        sources_found,
        vec![
            DeepSearchSource::Message,
            DeepSearchSource::Content,
            DeepSearchSource::Change
        ]
    );
    request.query.options.match_case = true;
    let sources_found: Vec<_> = search(workdir, request)
        .found
        .into_iter()
        .map(|found| found.source)
        .collect();
    assert_eq!(sources_found, vec![DeepSearchSource::Message]);
}

#[test]
fn cancellation_stops_the_search_with_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    commit_file(workdir, "a.txt", "needle\n", "a");
    let repo = open_repo(workdir);
    let token = CancellationToken::new();
    token.cancel();
    let result = repo.deep_search_impl(
        &query("needle", sources(true, true, true, true)),
        &token,
        &mut |_| {},
    );
    assert!(result.is_err());
}

#[test]
fn invalid_queries_fail_before_reading_anything() {
    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path();
    init_test_repo(workdir);
    let repo = open_repo(workdir);
    let mut request = query("(", sources(true, true, true, true));
    request.query.options.regex = true;
    let mut events = 0;
    assert!(
        repo.deep_search_impl(&request, &CancellationToken::new(), &mut |_| events += 1)
            .is_err()
    );
    assert_eq!(events, 0);
    let mut request = query("x", sources(true, true, true, true));
    request.query.include = vec!["a[".into()];
    assert!(
        repo.deep_search_impl(&request, &CancellationToken::new(), &mut |_| {})
            .is_err()
    );
}

// Match ranges are slices of ranges; one match is a one-element slice.
#![allow(clippy::single_range_in_vec_init)]

use super::render::grouped;
use super::rows::{ResultRow, ResultRows};
use super::*;
use gitcomet_core::deep_search::{DeepSearchChunk, DeepSearchCommit};
use gitcomet_state::deep_search::DeepSearchResults;
use std::path::Path;

fn chunk(groups: &[(DeepSearchSource, usize)]) -> DeepSearchChunk {
    let mut chunk = DeepSearchChunk::default();
    let worktree: Arc<Path> = Arc::from(Path::new("/repo"));
    for (ix, (source, hits)) in groups.iter().enumerate() {
        let commit =
            matches!(source, DeepSearchSource::Message | DeepSearchSource::Change).then(|| {
                DeepSearchCommit {
                    id: CommitId(format!("{ix:040}").into()),
                    summary: "summary".into(),
                    author: "a".into(),
                    time: std::time::SystemTime::UNIX_EPOCH,
                }
            });
        let path = (*source != DeepSearchSource::Message).then(|| PathBuf::from(format!("f{ix}")));
        chunk.begin_group(*source, &worktree, path, commit);
        for line in 0..*hits {
            chunk.push_hit(line as u32 + 1, None, b"needle", &[0..6]);
        }
        chunk.end_group();
    }
    chunk
}

fn results(chunks: Vec<DeepSearchChunk>) -> DeepSearchResults {
    let mut results = DeepSearchResults::default();
    for chunk in chunks {
        results.chunks.push(Arc::new(chunk));
    }
    results
}

#[test]
fn typing_leaves_out_changes_and_short_content_queries() {
    let draft = DeepSearchDraft {
        sources: DeepSearchSources {
            paths: true,
            contents: true,
            messages: true,
            changes: true,
        },
        ..DeepSearchDraft::default()
    };
    let typed = draft.query("a", false);
    assert!(!typed.sources.changes && !typed.sources.contents);
    assert!(typed.sources.paths && typed.sources.messages);
    assert!(draft.query("ab", false).sources.contents);
    let entered = draft.query("a", true);
    assert!(entered.sources.changes && entered.sources.contents);
}

#[test]
fn globs_split_on_commas_and_drop_blanks() {
    assert_eq!(
        split_patterns(" src/**, *.rs ,,\n target "),
        vec!["src/**", "*.rs", "target"]
    );
    let draft = DeepSearchDraft {
        include: "a, b".into(),
        ..DeepSearchDraft::default()
    };
    let query = draft.query("x", true);
    assert_eq!(query.include, vec!["a", "b"]);
    assert_eq!(DeepSearchDraft::from_query(&query).include, "a, b");
    assert!(draft.filters_changed());
    assert!(!DeepSearchDraft::default().filters_changed());
}

#[test]
fn rows_grow_with_appended_chunks_and_rebuild_for_another_search() {
    let mut rows = ResultRows::default();
    let first = chunk(&[(DeepSearchSource::Path, 1), (DeepSearchSource::Content, 2)]);
    let mut growing = results(vec![first]);
    assert!(rows.sync(&growing, None));
    // A path is one row; a file is its header and a row per line.
    assert_eq!(rows.len(), 4);
    assert_eq!(rows.first_hit(), Some(2));
    assert!(!rows.sync(&growing, None), "nothing new");

    growing
        .chunks
        .push(Arc::new(chunk(&[(DeepSearchSource::Message, 1)])));
    assert!(rows.sync(&growing, None));
    assert_eq!(rows.len(), 6);
    assert_eq!(
        rows.get(5),
        Some(&ResultRow::Hit {
            chunk: 1,
            group: 0,
            hit: 0
        })
    );

    let other = results(vec![
        chunk(&[(DeepSearchSource::Content, 1)]),
        chunk(&[(DeepSearchSource::Content, 1)]),
    ]);
    assert!(rows.sync(&other, None));
    assert_eq!(rows.len(), 4, "a new search's rows replace the old ones");

    assert!(rows.sync(&growing, Some(DeepSearchSource::Content)));
    assert_eq!(rows.len(), 3, "only the file and its two lines");
    assert!(rows.sync(&DeepSearchResults::default(), None));
    assert_eq!(rows.len(), 0);
}

#[test]
fn counts_are_grouped_by_thousands() {
    assert_eq!(grouped(0), "0");
    assert_eq!(grouped(999), "999");
    assert_eq!(grouped(1000), "1,000");
    assert_eq!(grouped(1234567), "1,234,567");
}

#[test]
fn history_only_reads_commits_and_typing_leaves_changes_for_enter() {
    let mut draft = DeepSearchDraft::default();
    assert!(!draft.history_only());
    draft.set_history_only(true);
    assert!(draft.history_only());

    let typed = draft.query("needle", false).sources;
    assert!(!typed.paths && !typed.contents && typed.messages && !typed.changes);
    let entered = draft.query("needle", true).sources;
    assert!(!entered.paths && !entered.contents && entered.messages && entered.changes);

    // Narrowing to one commit source keeps it history only; none at all does not.
    draft.sources.messages = false;
    assert!(draft.history_only());
    draft.sources.changes = false;
    assert!(!draft.history_only());

    draft.set_history_only(true);
    draft.set_history_only(false);
    assert_eq!(draft.sources, DeepSearchSources::default());
    assert!(!draft.history_only());
}

#[test]
fn a_restored_history_search_shows_history_only() {
    let mut draft = DeepSearchDraft::default();
    draft.set_history_only(true);
    let restored = DeepSearchDraft::from_query(&draft.query("needle", false));
    assert!(restored.history_only());
}

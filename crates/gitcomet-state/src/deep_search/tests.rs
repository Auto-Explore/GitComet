// Match ranges are slices of ranges; one match is a one-element slice.
#![allow(clippy::single_range_in_vec_init)]

use super::*;
use gitcomet_core::deep_search::DeepSearchSources;

#[test]
fn fraction_weights_commit_changes_and_counts_finished_sources_fully() {
    let mut state = DeepSearchState {
        query: Some(DeepSearchQuery {
            text: "x".into(),
            sources: DeepSearchSources {
                paths: true,
                contents: true,
                messages: false,
                changes: true,
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(state.fraction(), 0.0);
    state.sources_done[DeepSearchSource::Path.index()] = true;
    state.progress[DeepSearchSource::Content.index()] = Some(DeepSearchProgress {
        source: DeepSearchSource::Content,
        scanned: 1,
        total: Some(2),
    });
    // (1 + 0.5 + 0) / (1 + 1 + 3)
    assert!((state.fraction() - 0.3).abs() < 1e-6);
    assert_eq!(state.current_source(), Some(DeepSearchSource::Content));
}

#[test]
fn updates_merge_small_chunks_and_keep_only_the_latest_progress() {
    let mut update = DeepSearchUpdate::default();
    let root: Arc<std::path::Path> = Arc::from(std::path::Path::new("/r"));
    for path in ["a", "b"] {
        let mut chunk = DeepSearchChunk::default();
        chunk.begin_group(DeepSearchSource::Content, &root, Some(path.into()), None);
        chunk.push_hit(1, None, b"x", &[0..1]);
        update.record(DeepSearchEvent::Chunk(chunk));
    }
    for scanned in [1, 2] {
        update.record(DeepSearchEvent::Progress(DeepSearchProgress {
            source: DeepSearchSource::Content,
            scanned,
            total: None,
        }));
    }
    assert_eq!(update.chunks.len(), 1);
    assert_eq!(update.chunks[0].groups.len(), 2);
    assert_eq!(update.progress.len(), 1);
    assert_eq!(update.progress[0].scanned, 2);
}

//! The whole path from the find worker through publication and navigation.
//! Query the store before publishing the response to the view, as when a
//! background search finishes while another window is in front.
use super::*;

pub(super) fn dense_index(count: usize, helpers: bool) -> (HistoryIndexHandle, Vec<Commit>) {
    let snapshot = HistorySnapshot(format!("dense-{count}").into());
    let mut builder = HistoryIndexBuilder::new(snapshot, LogScope::AllBranches, 20).unwrap();
    let raw = |row: usize| {
        let mut id = [0; 20];
        id[..8].copy_from_slice(&((count - row) as u64).to_be_bytes());
        id
    };
    let mut commits = Vec::with_capacity(count);
    for row in 0..count {
        let stash = helpers && row.is_multiple_of(100) && row + 2 < count;
        let parents = [row + 1 + usize::from(stash), row + 1];
        let parents = &parents[..if stash {
            2
        } else {
            usize::from(row + 1 < count)
        }];
        let ids = parents
            .iter()
            .map(|&parent| raw(parent))
            .collect::<Vec<_>>();
        let id = raw(row);
        builder
            .push(&id, ids.iter().map(|id| id.as_slice()), stash)
            .unwrap();
        commits.push(Commit {
            id: CommitId(gitcomet_core::hex::encode(&id).into()),
            parent_ids: ids
                .iter()
                .map(|id| CommitId(gitcomet_core::hex::encode(id).into()))
                .collect(),
            summary: "needle".into(),
            author: "author".into(),
            time: SystemTime::UNIX_EPOCH,
        });
    }
    (builder.finish(&CancellationToken::new()).unwrap(), commits)
}

fn dense_search(cx: &mut gpui::TestAppContext, count: usize, helpers: bool) {
    let (index, commits) = dense_index(count, helpers);
    let (view, store, cx, backend) =
        mount_indexed_find_history(cx, ScanMode::Serve, index.clone(), commits);
    open_find_with_shortcut(cx, &view);
    let query = plain_query("author");
    let shown = cx.update(|_, app| {
        history_view(&view, app)
            .read(app)
            .indexed
            .presentation
            .clone()
            .unwrap()
    });
    let send = |query: Option<HistoryFindQuery>| {
        store.dispatch(Msg::HistoryFind(HistoryFindMsg::Find {
            repo_id: FIND_REPO_ID,
            request: query.map(|query| shown.find_request(query)),
        }))
    };
    let mut prior = None;
    for replay in [false, true] {
        let started = Instant::now();
        send(query.clone());
        wait_for_store(cx, &view, "dense search", || {
            let results = store_find(&store);
            results.query == query && results.done
        });
        let result = store_find(&store);
        let store_elapsed = started.elapsed();
        assert!(result.match_rows().eq(0..count));
        cx.update(|_, app| history_view(&view, app).update(app, |history, _| {
            history.state = store.snapshot();
            history.set_history_find_query("author", false);
            let start = Instant::now();
            let matches = history.history_find_matches().unwrap();
            let lookup = start.elapsed();
            let shown = history.indexed.presentation.as_ref().unwrap();
            let reference = (0..count).filter_map(|row| shown.graph.projection.visible_position(row));
            assert!(matches.visible.iter().eq(reference));
            assert_eq!(matches.visible.len(), count - (if helpers {count / 100} else {0}));
            assert_eq!(matches.visible.last(), Some(matches.visible.len()-1));
            let crate::view::panes::history::find::VisibleRows::Indexed(displayed) = &matches.visible else {
                panic!("the view copied the search into local storage")
            };
            assert!(Arc::ptr_eq(displayed, &result.visible));
            eprintln!("dense rows={count} helpers={helpers} replay={replay} store={store_elapsed:?} ui={lookup:?} shared=true raw_bytes={}",
                result.matches.iter().map(|chunk| std::mem::size_of_val(chunk.as_ref())).sum::<usize>());
            history.set_history_find_query("", false);
        }));
        if let Some(old) = &prior {
            let old: &HistoryFindState = old;
            assert!(
                old.matches.len() == result.matches.len()
                    && old
                        .matches
                        .iter()
                        .zip(result.matches.iter())
                        .all(|(a, b)| Arc::ptr_eq(a, b)),
                "cached replay copied the hits"
            );
        }
        prior = Some(result);
        assert_eq!(backend.scans_started(), 1);
        send(None);
        wait_for_store(cx, &view, "suspended search", || {
            store_find(&store).query.is_none()
        });
    }
}

#[gpui::test]
fn indexed_dense_matches_are_shared_on_replay(cx: &mut gpui::TestAppContext) {
    dense_search(cx, 100_000, false);
}

#[gpui::test]
fn indexed_dense_matches_hide_stash_helpers_on_replay(cx: &mut gpui::TestAppContext) {
    dense_search(cx, 100_000, true);
}

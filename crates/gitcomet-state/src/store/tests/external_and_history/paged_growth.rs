use super::*;

const BATCH: usize = 200;
const LIMIT: usize = 50_000;

fn next_page(start: usize) -> Arc<LogPage> {
    let end = start + BATCH;
    let id = |row| CommitId(format!("{row:040x}").into());
    Arc::new(LogPage {
        commits: (start..end)
            .map(|row| Commit {
                id: id(row),
                parent_ids: std::iter::once(id(row + 1)).collect(),
                summary: "Change a line".into(),
                author: "Alex".into(),
                time: SystemTime::UNIX_EPOCH,
            })
            .collect(),
        next_cursor: (end < LIMIT).then(|| LogCursor {
            last_seen: id(end - 1),
            resume_from: None,
            resume_token: None,
        }),
    })
}

fn paged_history(first: Arc<LogPage>) -> AppState {
    let mut state = AppState::test_default();
    let repo_id = RepoId(1);
    let scope = LogScope::CurrentBranch;
    let mut repo = RepoState::new_opening(
        repo_id,
        RepoSpec {
            workdir: "/tmp/paged".into(),
        },
    );
    repo.history_state.history_scope = scope;
    repo.set_log(Loadable::Ready(first));
    state.repos.push(repo);
    state.active_repo = Some(repo_id);
    state
}

fn next_reply(repo: &mut RepoState, page: Arc<LogPage>) -> Msg {
    let cursor = repo.history_state.log.ready().unwrap().next_cursor.clone();
    let scope = repo.history_state.history_scope;
    repo.history_state.log_loading_more = true;
    let seq = expect_log_reply(repo, scope, None, cursor.clone());
    Msg::Internal(crate::msg::InternalMsg::LogLoaded {
        repo_id: repo.id,
        seq,
        scope,
        cursor,
        result: Ok(page.into()),
    })
}

#[test]
fn appending_shared_history_keeps_the_display_and_backend_pages_intact() {
    let mut repos = RepositoryRuntimes::default();
    let shown = next_page(0);
    let cached = next_page(BATCH);
    let mut state = paged_history(shown.clone());
    let msg = next_reply(&mut state.repos[0], cached.clone());
    let _effects = reduce(&mut repos, &AtomicU64::new(1), &mut state, msg);
    let combined = state.repos[0].history_state.log.ready().unwrap();
    assert_eq!(shown, next_page(0));
    assert_eq!(cached, next_page(BATCH));
    assert_eq!(combined.commits[..BATCH], shown.commits);
    assert_eq!(combined.commits[BATCH..], cached.commits);
    assert_eq!(combined.next_cursor, cached.next_cursor);
    assert!(Arc::ptr_eq(
        &shown.commits[0].summary,
        &combined.commits[0].summary
    ));
    assert!(Arc::ptr_eq(
        &cached.commits[0].summary,
        &combined.commits[BATCH].summary
    ));
}

#[test]
#[ignore = "retained and unshared paged history reducer measurement"]
fn paged_history_snapshot_growth() {
    for retained in [false, true] {
        let mut repos = RepositoryRuntimes::default();
        let id_alloc = AtomicU64::new(1);
        let mut state = paged_history(next_page(0));
        let mut times = Vec::new();
        let mut copied = 0;
        for start in (BATCH..LIMIT).step_by(BATCH) {
            let repo = &mut state.repos[0];
            let page = repo.history_state.log.ready().unwrap();
            let shown = retained.then(|| page.clone());
            assert_eq!(Arc::strong_count(page), if retained { 2 } else { 1 });
            let msg = next_reply(repo, next_page(start));
            let then = std::time::Instant::now();
            let _effects = reduce(&mut repos, &id_alloc, &mut state, msg);
            times.push(then.elapsed().as_nanos());
            let current = state.repos[0].history_state.log.ready().unwrap();
            assert_eq!(current.commits.len(), start + BATCH);
            if let Some(shown) = shown {
                assert_eq!(shown.commits.len(), start);
                assert!(Arc::ptr_eq(
                    &shown.commits[0].summary,
                    &current.commits[0].summary
                ));
                if !std::ptr::eq(&shown.commits[0], &current.commits[0]) {
                    copied += shown.commits.len();
                }
            }
        }
        let last = *times.last().unwrap();
        times.sort_unstable();
        eprintln!(
            "retained={retained} prefix_records_copied={copied} total_ns={} p50_ns={} p95_ns={} last_ns={last}",
            times.iter().sum::<u128>(),
            times[times.len() / 2],
            times[times.len() * 95 / 100]
        );
    }
}

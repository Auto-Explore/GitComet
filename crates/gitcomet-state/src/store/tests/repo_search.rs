use super::*;
use crate::repo_search::{RepoSearchEffect, RepoSearchMsg, RepoSearchOutcome, RepoSearchStatus};
use gitcomet_core::commit_search::{CommitSearchHit, CommitSearchPage, CommitSearchQuery};

fn send(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    reduce(&mut repos, &id_alloc, state, msg)
}

fn start(state: &mut AppState, targets: &[&str]) -> Vec<Effect> {
    send(
        state,
        Msg::RepoSearch(RepoSearchMsg::Start {
            query: CommitSearchQuery::new("fix"),
            targets: targets.iter().map(PathBuf::from).collect(),
        }),
    )
}

fn searched_targets(effects: &[Effect]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::RepoSearch(RepoSearchEffect::Search { target, .. }) => Some(target.clone()),
            _ => None,
        })
        .collect()
}

fn hit(id: &str, time: i64) -> CommitSearchHit {
    CommitSearchHit {
        id: CommitId(id.into()),
        time,
        author: "Ada".into(),
        summary: format!("fix {id}"),
        message: format!("fix {id}"),
    }
}

fn reply(request: u64, target: &str, hits: Vec<CommitSearchHit>) -> Msg {
    Msg::Internal(crate::msg::InternalMsg::RepoSearchFinished {
        request,
        target: PathBuf::from(target),
        result: Ok(RepoSearchOutcome {
            page: CommitSearchPage {
                hits,
                more: false,
                truncated_output: false,
            },
            common_dir: Some(PathBuf::from(target).join(".git")),
        }),
    })
}

fn failure(request: u64, target: &str) -> Msg {
    Msg::Internal(crate::msg::InternalMsg::RepoSearchFinished {
        request,
        target: PathBuf::from(target),
        result: Err(Error::new(ErrorKind::Backend("boom".into()))),
    })
}

#[test]
fn each_target_is_searched_once_and_hits_merge_newest_first() {
    let mut state = AppState::test_default();
    let effects = start(&mut state, &["/a", "/b", "/a"]);
    assert_eq!(
        searched_targets(&effects),
        [PathBuf::from("/a"), PathBuf::from("/b")]
    );
    let request = state.repo_search.request();
    send(&mut state, reply(request, "/a", vec![hit("aa", 5)]));
    assert!(state.repo_search.is_searching());
    send(
        &mut state,
        reply(request, "/b", vec![hit("bb", 9), hit("bc", 1)]),
    );
    assert!(!state.repo_search.is_searching());
    let order: Vec<_> = state
        .repo_search
        .hits
        .iter()
        .map(|hit| hit.hit.id.0.to_string())
        .collect();
    assert_eq!(order, ["bb", "aa", "bc"]);
    assert_eq!(state.repo_search.matching_repositories(), 2);
}

#[test]
fn a_stale_requests_reply_is_ignored() {
    let mut state = AppState::test_default();
    start(&mut state, &["/a"]);
    let old = state.repo_search.request();
    start(&mut state, &["/a"]);
    send(&mut state, reply(old, "/a", vec![hit("aa", 5)]));
    assert!(state.repo_search.hits.is_empty());
    assert!(state.repo_search.is_searching());
}

#[test]
fn a_failed_target_keeps_the_others_hits_and_retry_searches_only_it() {
    let mut state = AppState::test_default();
    start(&mut state, &["/a", "/b"]);
    let request = state.repo_search.request();
    send(&mut state, reply(request, "/a", vec![hit("aa", 5)]));
    send(&mut state, failure(request, "/b"));
    assert_eq!(state.repo_search.hits.len(), 1);
    assert_eq!(
        state.repo_search.targets[1].status,
        RepoSearchStatus::Failed("boom".into())
    );

    let effects = send(&mut state, Msg::RepoSearch(RepoSearchMsg::Retry));
    assert_eq!(searched_targets(&effects), [PathBuf::from("/b")]);
    assert_eq!(state.repo_search.hits.len(), 1);
    send(&mut state, reply(request, "/b", vec![hit("bb", 9)]));
    assert_eq!(state.repo_search.hits.len(), 2);
}

#[test]
fn a_second_checkout_of_the_same_repository_is_a_duplicate() {
    let mut state = AppState::test_default();
    start(&mut state, &["/a", "/a-worktree"]);
    let request = state.repo_search.request();
    send(&mut state, reply(request, "/a", vec![hit("aa", 5)]));
    send(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoSearchFinished {
            request,
            target: PathBuf::from("/a-worktree"),
            result: Ok(RepoSearchOutcome {
                page: CommitSearchPage {
                    hits: vec![hit("aa", 5)],
                    more: false,
                    truncated_output: false,
                },
                common_dir: Some(PathBuf::from("/a/.git")),
            }),
        }),
    );
    assert_eq!(
        state.repo_search.targets[1].status,
        RepoSearchStatus::Duplicate
    );
    assert_eq!(state.repo_search.hits.len(), 1);
}

#[test]
fn cancel_stops_searching_and_clear_forgets() {
    let mut state = AppState::test_default();
    start(&mut state, &["/a"]);
    let request = state.repo_search.request();
    let token = match &start(&mut state, &["/a"])[0] {
        Effect::RepoSearch(RepoSearchEffect::Search { cancellation, .. }) => cancellation.clone(),
        _ => unreachable!(),
    };
    assert_ne!(request, state.repo_search.request());
    send(&mut state, Msg::RepoSearch(RepoSearchMsg::Cancel));
    assert!(token.is_cancelled());
    assert_eq!(
        state.repo_search.targets[0].status,
        RepoSearchStatus::Cancelled
    );
    send(&mut state, Msg::RepoSearch(RepoSearchMsg::Clear));
    assert!(state.repo_search.query.is_none());
    assert!(state.repo_search.targets.is_empty());
}

#[test]
fn invalid_queries_start_nothing() {
    let mut state = AppState::test_default();
    let effects = send(
        &mut state,
        Msg::RepoSearch(RepoSearchMsg::Start {
            query: CommitSearchQuery::new("two\nlines"),
            targets: vec![PathBuf::from("/a")],
        }),
    );
    assert!(effects.is_empty());
    assert!(state.repo_search.query.is_none());
}

#[test]
fn the_preview_loads_files_then_one_patch_and_drops_stale_replies() {
    let mut state = AppState::test_default();
    let commit = CommitId("abcd1234".into());
    let effects = send(
        &mut state,
        Msg::RepoSearch(RepoSearchMsg::Preview {
            repo: PathBuf::from("/a"),
            commit: commit.clone(),
            path: None,
        }),
    );
    assert_eq!(effects.len(), 1);
    let request = state.repo_search.preview.request;
    send(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoSearchPreviewLoaded {
            request: request.wrapping_sub(1),
            path: None,
            result: Ok(crate::repo_search::RepoSearchPreviewData::Files(Vec::new())),
        }),
    );
    assert!(state.repo_search.preview.files.is_loading());
    let effects = send(
        &mut state,
        Msg::RepoSearch(RepoSearchMsg::Preview {
            repo: PathBuf::from("/a"),
            commit,
            path: Some("src/lib.rs".into()),
        }),
    );
    assert_eq!(effects.len(), 1, "the file list is not read again");
    send(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::RepoSearchPreviewLoaded {
            request,
            path: Some("src/lib.rs".into()),
            result: Ok(crate::repo_search::RepoSearchPreviewData::Patch {
                path: "src/lib.rs".into(),
                text: "+line".into(),
            }),
        }),
    );
    assert_eq!(
        state
            .repo_search
            .preview
            .patch
            .ready()
            .map(|text| text.as_ref()),
        Some("+line")
    );
}

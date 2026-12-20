// Match ranges are slices of ranges; one match is a one-element slice.
#![allow(clippy::single_range_in_vec_init)]

use super::*;
use crate::deep_search::DeepSearchUpdate;
use crate::model::{Loadable, RepoId, RepoState};
use gitcomet_core::deep_search::{
    DeepSearchChunk, DeepSearchProgress, DeepSearchQuery, DeepSearchSource,
};
use gitcomet_core::domain::RepoSpec;
use gitcomet_core::error::{Error, ErrorKind};
use std::path::Path;

const TAB: DeepSearchScope = DeepSearchScope::Repository(RepoId(1));

fn fixture() -> AppState {
    AppState {
        repos: vec![RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: "/tmp/deep".into(),
            },
        )],
        ..Default::default()
    }
}

fn query(text: &str) -> DeepSearchQuery {
    DeepSearchQuery {
        text: text.into(),
        ..Default::default()
    }
}

fn start(state: &mut AppState, text: &str) -> Option<DeepSearchEffect> {
    let mut effects = reduce(
        state,
        DeepSearchMsg::Start {
            scope: TAB,
            query: query(text),
        },
    );
    match effects.pop() {
        Some(Effect::DeepSearch(effect)) => Some(effect),
        Some(_) => panic!("unexpected effect"),
        None => None,
    }
}

fn chunk(path: &str) -> DeepSearchChunk {
    let mut chunk = DeepSearchChunk::default();
    let root: Arc<Path> = Arc::from(Path::new("/tmp/deep"));
    chunk.begin_group(DeepSearchSource::Content, &root, Some(path.into()), None);
    chunk.push_hit(1, None, b"needle", &[0..6]);
    chunk.end_group();
    chunk
}

fn update(state: &mut AppState, seq: u64, update: DeepSearchUpdate) {
    reduce(
        state,
        DeepSearchMsg::Update {
            scope: TAB,
            seq,
            update,
        },
    );
}

fn finish(state: &mut AppState, seq: u64, result: gitcomet_core::services::Result<()>) {
    reduce(
        state,
        DeepSearchMsg::Finished {
            scope: TAB,
            seq,
            result,
        },
    );
}

fn search(state: &AppState) -> &crate::deep_search::DeepSearchState {
    &state.repos[0].deep_search
}

#[test]
fn start_runs_a_search_and_updates_accumulate_results_and_progress() {
    let mut state = fixture();
    let effect = start(&mut state, "needle").unwrap();
    assert!(search(&state).is_running());
    assert!(effect.previous.is_none());

    update(
        &mut state,
        effect.seq,
        DeepSearchUpdate {
            chunks: vec![chunk("a"), chunk("b")],
            progress: vec![DeepSearchProgress {
                source: DeepSearchSource::Content,
                scanned: 5,
                total: Some(10),
            }],
            done: vec![DeepSearchSource::Path],
            warnings: vec!["skipped".into()],
            ..Default::default()
        },
    );
    let current = search(&state);
    assert_eq!(current.results.hits, 2);
    assert_eq!(
        current.results.hits_by_source[DeepSearchSource::Content.index()],
        2
    );
    assert!(current.sources_done[DeepSearchSource::Path.index()]);
    assert_eq!(current.warnings.as_slice(), ["skipped".to_owned()]);
    assert_eq!(current.current_source(), Some(DeepSearchSource::Message));

    finish(&mut state, effect.seq, Ok(()));
    assert_eq!(search(&state).status, DeepSearchStatus::Done);
}

#[test]
fn stale_replies_are_dropped_after_a_new_search_starts() {
    let mut state = fixture();
    let first = start(&mut state, "foo").unwrap();
    let second = start(&mut state, "bar").unwrap();
    assert_ne!(first.seq, second.seq);
    assert!(first.cancellation.is_cancelled());

    update(
        &mut state,
        first.seq,
        DeepSearchUpdate {
            chunks: vec![chunk("stale")],
            ..Default::default()
        },
    );
    finish(&mut state, first.seq, Ok(()));
    assert_eq!(search(&state).results.hits, 0);
    assert!(search(&state).is_running());
}

#[test]
fn a_refining_query_carries_the_finished_results() {
    let mut state = fixture();
    let first = start(&mut state, "need").unwrap();
    update(
        &mut state,
        first.seq,
        DeepSearchUpdate {
            chunks: vec![chunk("a")],
            ..Default::default()
        },
    );
    finish(&mut state, first.seq, Ok(()));

    let refined = start(&mut state, "needle").unwrap();
    assert_eq!(refined.previous.unwrap().hits, 1);
    assert!(search(&state).refined);

    // An unfinished search proves nothing about where matches are.
    let unfinished = start(&mut state, "needles").unwrap();
    assert!(unfinished.previous.is_none());
}

#[test]
fn cancel_keeps_results_and_clear_forgets_them() {
    let mut state = fixture();
    let effect = start(&mut state, "needle").unwrap();
    update(
        &mut state,
        effect.seq,
        DeepSearchUpdate {
            chunks: vec![chunk("a")],
            ..Default::default()
        },
    );
    reduce(&mut state, DeepSearchMsg::Cancel { scope: TAB });
    assert_eq!(search(&state).status, DeepSearchStatus::Cancelled);
    assert_eq!(search(&state).results.hits, 1);
    assert!(effect.cancellation.is_cancelled());

    reduce(&mut state, DeepSearchMsg::Clear { scope: TAB });
    assert_eq!(search(&state).status, DeepSearchStatus::Idle);
    assert!(search(&state).query.is_none());
    assert_eq!(search(&state).results.hits, 0);
}

#[test]
fn failures_and_cancellation_from_the_worker_end_the_search() {
    let mut state = fixture();
    let effect = start(&mut state, "a").unwrap();
    finish(
        &mut state,
        effect.seq,
        Err(Error::new(ErrorKind::Backend("boom".into()))),
    );
    assert!(matches!(search(&state).status, DeepSearchStatus::Failed(_)));

    let effect = start(&mut state, "b").unwrap();
    finish(
        &mut state,
        effect.seq,
        Err(Error::new(ErrorKind::Cancelled)),
    );
    assert_eq!(search(&state).status, DeepSearchStatus::Cancelled);
}

#[test]
fn an_empty_query_clears_and_the_same_query_does_not_restart() {
    let mut state = fixture();
    let effect = start(&mut state, "needle").unwrap();
    assert!(start(&mut state, "needle").is_none());
    assert!(!effect.cancellation.is_cancelled());
    assert!(start(&mut state, "").is_none());
    assert!(effect.cancellation.is_cancelled());
    assert_eq!(search(&state).status, DeepSearchStatus::Idle);
}

#[test]
fn a_running_search_pins_its_tab() {
    let mut state = fixture();
    assert!(!crate::store::repository_budget::has_unfinished_operation(
        &state.repos[0]
    ));
    start(&mut state, "needle").unwrap();
    assert!(crate::store::repository_budget::has_unfinished_operation(
        &state.repos[0]
    ));
}

#[test]
fn remembering_a_query_persists_it_once_the_repository_is_open() {
    let mut state = fixture();
    let remember = |state: &mut AppState, text: &str| {
        reduce(
            state,
            DeepSearchMsg::Remember {
                repo_id: RepoId(1),
                text: text.into(),
            },
        )
    };
    assert!(
        remember(&mut state, "needle").is_empty(),
        "still opening: no record yet"
    );
    state.repos[0].open = Loadable::Ready(());
    assert!(
        remember(&mut state, "  ").is_empty(),
        "blank queries are not history"
    );
    let effects = remember(&mut state, " needle ");
    assert!(matches!(
        effects.as_slice(),
        [Effect::Persistence(crate::msg::PersistenceEffect::UpdateRepositoryPreferences {
            update: crate::model::RepositoryPreferenceUpdate::DeepSearchQuery(text),
            ..
        })] if text == "needle"
    ));
}

#[test]
fn search_history_keeps_the_latest_first_without_repeats() {
    let mut prefs = crate::model::SharedRepositoryPreferences::default();
    for query in ["a", "b", "a"] {
        prefs.apply(&crate::model::RepositoryPreferenceUpdate::DeepSearchQuery(
            query.into(),
        ));
    }
    assert_eq!(prefs.deep_search_history, vec!["a", "b"]);
    for ix in 0..60 {
        prefs.apply(&crate::model::RepositoryPreferenceUpdate::DeepSearchQuery(
            format!("q{ix}"),
        ));
    }
    assert_eq!(
        prefs.deep_search_history.len(),
        crate::model::DEEP_SEARCH_HISTORY_LEN
    );
    assert_eq!(prefs.deep_search_history[0], "q59");
}

fn workspace_fixture() -> AppState {
    let ready = |id: u64, workdir: &str, common: &str| {
        let mut repo = RepoState::new_opening(
            RepoId(id),
            RepoSpec {
                workdir: workdir.into(),
            },
        );
        repo.open = Loadable::Ready(());
        repo.common_dir = Some(Arc::from(Path::new(common)));
        repo
    };
    let loading = RepoState::new_opening(
        RepoId(4),
        RepoSpec {
            workdir: "/w/loading".into(),
        },
    );
    AppState {
        repos: vec![
            ready(1, "/w/app", "/w/app/.git"),
            ready(2, "/w/lib", "/w/lib/.git"),
            // A linked worktree of the first: same history.
            ready(3, "/w/app-feature", "/w/app/.git"),
            loading,
        ],
        active_repo: Some(RepoId(2)),
        ..Default::default()
    }
}

fn start_workspace(state: &mut AppState, text: &str) -> DeepSearchEffect {
    let mut effects = reduce(
        state,
        DeepSearchMsg::Start {
            scope: DeepSearchScope::Workspace,
            query: query(text),
        },
    );
    match effects.pop() {
        Some(Effect::DeepSearch(effect)) => effect,
        other => panic!("expected a search, got {other:?}"),
    }
}

#[test]
fn a_workspace_search_reads_open_repositories_active_first_and_each_history_once() {
    let mut state = workspace_fixture();
    let effect = start_workspace(&mut state, "needle");
    let targets: Vec<_> = effect
        .targets
        .iter()
        .map(|target| (target.repo_id, target.workdir.to_path_buf(), target.history))
        .collect();
    assert_eq!(
        targets,
        vec![
            (RepoId(2), "/w/lib".into(), true),
            (RepoId(1), "/w/app".into(), true),
            (RepoId(3), "/w/app-feature".into(), false),
        ]
    );
    assert_eq!(effect.scope, DeepSearchScope::Workspace);
    assert!(state.workspace_search.is_running());
    assert_eq!(state.workspace_search.targets, 3);
    // Tab searches are left alone.
    assert!(
        state
            .repos
            .iter()
            .all(|repo| repo.deep_search.query.is_none())
    );
}

#[test]
fn workspace_progress_counts_finished_repositories_and_resets_per_repository() {
    let mut state = workspace_fixture();
    let effect = start_workspace(&mut state, "needle");
    let started = |index: usize, sources| crate::deep_search::DeepSearchTargetStart {
        index,
        workdir: Arc::from(Path::new("/w/app")),
        sources,
    };
    let sources = query("needle").sources;
    reduce(
        &mut state,
        DeepSearchMsg::Update {
            scope: DeepSearchScope::Workspace,
            seq: effect.seq,
            update: DeepSearchUpdate {
                started: Some(started(0, sources)),
                done: vec![DeepSearchSource::Path],
                ..Default::default()
            },
        },
    );
    assert!(state.workspace_search.sources_done[DeepSearchSource::Path.index()]);
    let history_free = gitcomet_core::deep_search::DeepSearchSources {
        messages: false,
        changes: false,
        ..sources
    };
    reduce(
        &mut state,
        DeepSearchMsg::Update {
            scope: DeepSearchScope::Workspace,
            seq: effect.seq,
            update: DeepSearchUpdate {
                started: Some(started(2, history_free)),
                ..Default::default()
            },
        },
    );
    let search = &state.workspace_search;
    assert_eq!(search.targets_done, 2);
    assert!(!search.sources_done[DeepSearchSource::Path.index()]);
    assert_eq!(search.current_source(), Some(DeepSearchSource::Path));
    assert!((search.fraction() - 2.0 / 3.0).abs() < 1e-6);
    assert!(search.is_workspace());

    reduce(
        &mut state,
        DeepSearchMsg::Finished {
            scope: DeepSearchScope::Workspace,
            seq: effect.seq,
            result: Ok(()),
        },
    );
    assert_eq!(state.workspace_search.status, DeepSearchStatus::Done);
    assert_eq!(state.workspace_search.fraction(), 1.0);
}

#[test]
fn a_workspace_search_with_no_open_repository_starts_nothing() {
    let mut state = fixture();
    let effects = reduce(
        &mut state,
        DeepSearchMsg::Start {
            scope: DeepSearchScope::Workspace,
            query: query("needle"),
        },
    );
    assert!(effects.is_empty());
    assert!(state.workspace_search.query.is_none());
}

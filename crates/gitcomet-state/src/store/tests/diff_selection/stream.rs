use super::*;
use crate::model::{DiffSelectionMode, StreamScope};
use gitcomet_core::domain::RepoStatus;

const REPO: RepoId = RepoId(1);

fn modified(path: &str) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind: FileStatusKind::Modified,
        conflict: None,
    }
}

/// A repo with `a.rs` and `b.rs` unstaged and `c.rs` staged.
fn stream_state(mode: DiffSelectionMode) -> AppState {
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: "/tmp/stream-repo".into(),
        },
    );
    repo.set_open(Loadable::Ready(()));
    repo.set_status(Loadable::Ready(Arc::new(RepoStatus {
        staged: Arc::new(vec![modified("c.rs")]),
        unstaged: Arc::new(vec![modified("a.rs"), modified("b.rs")]),
    })));
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(REPO);
    state.diff_selection_mode = mode;
    state
}

fn dispatch(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    reduce(&mut Default::default(), &AtomicU64::new(1), state, msg)
}

fn unstaged(path: &str) -> DiffTarget {
    DiffTarget::working_tree(PathBuf::from(path), DiffArea::Unstaged)
}

fn select(state: &mut AppState, target: DiffTarget) -> Vec<Effect> {
    dispatch(
        state,
        Msg::SelectDiff {
            repo_id: REPO,
            target,
        },
    )
}

/// Effects that load content into History's selected diff.
fn content_loads(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::LoadSelectedDiff { .. }
                    | Effect::LoadDiff { .. }
                    | Effect::LoadDiffFile { .. }
                    | Effect::LoadDiffPreviewTextFile { .. }
                    | Effect::LoadSubmoduleSummary { .. }
                    | Effect::LoadDiffFileImage { .. }
            )
        })
        .count()
}

fn repo(state: &AppState) -> &RepoState {
    &state.repos[0]
}

#[test]
fn a_selection_the_stream_owns_loads_nothing() {
    let mut state = stream_state(DiffSelectionMode::Stream);

    let effects = select(&mut state, unstaged("a.rs"));

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let diff = &repo(&state).diff_state;
    assert_eq!(diff.diff_target, Some(unstaged("a.rs")));
    assert_eq!(
        diff.stream_scope,
        Some(StreamScope::Worktree {
            area: DiffArea::Unstaged
        })
    );
    assert!(matches!(diff.diff, Loadable::NotLoaded));
    assert!(matches!(diff.diff_file, Loadable::NotLoaded));
    assert!(!matches!(diff.text_attributes, Loadable::Loading));
}

/// Loads planned by any other reducer path are withheld too: here a reload
/// for a new encoding.
#[test]
fn a_reload_of_a_selection_the_stream_owns_loads_nothing() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));

    let effects = dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: gitcomet_core::text_format::TextOverride {
                encoding: gitcomet_core::text_format::TextEncoding::from_label("koi8-r"),
                ..Default::default()
            },
        },
    );

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let diff = &repo(&state).diff_state;
    assert!(matches!(diff.diff, Loadable::NotLoaded));
    assert!(!matches!(diff.text_attributes, Loadable::Loading));
}

#[test]
fn a_single_file_selection_still_loads() {
    let mut state = stream_state(DiffSelectionMode::Single);

    let effects = select(&mut state, unstaged("a.rs"));

    assert!(content_loads(&effects) > 0, "{effects:?}");
    assert_eq!(repo(&state).diff_state.stream_scope, None);
}

#[test]
fn a_selection_replacing_a_loaded_file_leaves_none_of_its_content() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));
    state.repos[0].diff_state.diff = Loadable::Ready(Arc::new(gitcomet_core::domain::Diff {
        target: unstaged("a.rs"),
        lines: vec![],
    }));
    dispatch(
        &mut state,
        Msg::SetDiffSelectionMode {
            mode: DiffSelectionMode::Stream,
        },
    );

    select(&mut state, unstaged("b.rs"));

    assert!(matches!(repo(&state).diff_state.diff, Loadable::NotLoaded));
}

#[test]
fn a_click_requests_a_scroll_and_the_viewed_report_does_not() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let requested = repo(&state).diff_state.selection_request_rev;
    let history = repo(&state).navigation.main_history.entries.len();

    let effects = dispatch(
        &mut state,
        Msg::StreamViewedChanged {
            repo_id: REPO,
            target: unstaged("b.rs"),
        },
    );

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let repo = repo(&state);
    assert_eq!(repo.diff_state.diff_target, Some(unstaged("b.rs")));
    assert_eq!(repo.diff_state.selection_request_rev, requested);
    assert_eq!(repo.navigation.main_history.entries.len(), history);

    let mut clicked = state.clone();
    select(&mut clicked, unstaged("a.rs"));
    assert_ne!(
        clicked.repos[0].diff_state.selection_request_rev, requested,
        "a click asks the stream to scroll"
    );
}

#[test]
fn the_viewed_report_is_refused_for_a_file_the_stream_does_not_own() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    state.repos[0].set_status(Loadable::Ready(Arc::new(RepoStatus {
        staged: Arc::default(),
        unstaged: Arc::new(vec![
            modified("a.rs"),
            FileStatus {
                path: PathBuf::from("conflicted.rs"),
                kind: FileStatusKind::Conflicted,
                conflict: None,
            },
        ]),
    })));
    select(&mut state, unstaged("a.rs"));
    let before = repo(&state).diff_state.diff_state_rev;

    let effects = dispatch(
        &mut state,
        Msg::StreamViewedChanged {
            repo_id: REPO,
            target: unstaged("conflicted.rs"),
        },
    );

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("a.rs")));
    assert_eq!(repo(&state).diff_state.diff_state_rev, before);
}

#[test]
fn the_viewed_report_is_refused_outside_stream_mode() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));

    let effects = dispatch(
        &mut state,
        Msg::StreamViewedChanged {
            repo_id: REPO,
            target: unstaged("b.rs"),
        },
    );

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("a.rs")));
}

#[test]
fn content_views_and_listless_targets_still_load_in_stream_mode() {
    let preview = |state: &mut AppState| {
        dispatch(
            state,
            Msg::OpenFileContent {
                repo_id: REPO,
                source: gitcomet_core::domain::FileSource::WorkingDirectory,
                path: PathBuf::from("a.rs"),
            },
        )
    };
    let editor = |state: &mut AppState| {
        dispatch(
            state,
            Msg::OpenFileEditor {
                repo_id: REPO,
                path: PathBuf::from("a.rs"),
            },
        )
    };
    let unlisted = |state: &mut AppState| select(state, unstaged("not-in-status.rs"));
    let pathless_range = |state: &mut AppState| {
        select(
            state,
            DiffTarget::commit_range(CommitId("base".into()), None, None),
        )
    };
    type Route = fn(&mut AppState) -> Vec<Effect>;
    let routes: [(&str, Route); 4] = [
        ("preview", preview),
        ("editor", editor),
        ("unlisted", unlisted),
        ("path-less range", pathless_range),
    ];
    for (name, route) in routes {
        let mut state = stream_state(DiffSelectionMode::Stream);
        select(&mut state, unstaged("b.rs"));

        let effects = route(&mut state);

        assert_eq!(repo(&state).diff_state.stream_scope, None, "{name}");
        if name != "path-less range" {
            assert!(content_loads(&effects) > 0, "{name}: {effects:?}");
        }
    }
}

#[test]
fn staging_the_selected_file_keeps_the_stream_and_dismissing_it_ends_it() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));

    diff_selection_after_status_action(&mut state, "a.rs");
    assert_eq!(repo(&state).diff_state.diff_target, None);
    assert!(
        repo(&state).diff_state.stream_scope.is_some(),
        "staging the viewed file must not close the stream"
    );

    select(&mut state, unstaged("b.rs"));
    dispatch(&mut state, Msg::ClearDiffSelection { repo_id: REPO });
    assert_eq!(repo(&state).diff_state.stream_scope, None);
}

fn diff_selection_after_status_action(state: &mut AppState, path: &str) {
    finish_status_action(
        state,
        REPO,
        RepoActionKind::StagePath,
        vec![PathBuf::from(path)],
        true,
    );
}

#[test]
fn leaving_stream_mode_loads_the_selected_file_once() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));

    let effects = dispatch(
        &mut state,
        Msg::SetDiffSelectionMode {
            mode: DiffSelectionMode::Single,
        },
    );

    assert_eq!(state.diff_selection_mode, DiffSelectionMode::Single);
    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::LoadSelectedDiff { .. }))
            .count(),
        1,
        "{effects:?}"
    );
}

#[test]
fn entering_stream_mode_takes_over_the_selection_and_requests_its_scroll() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));
    let requested = repo(&state).diff_state.selection_request_rev;

    let effects = dispatch(
        &mut state,
        Msg::SetDiffSelectionMode {
            mode: DiffSelectionMode::Stream,
        },
    );

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let diff = &repo(&state).diff_state;
    assert!(diff.stream_scope.is_some());
    assert_ne!(diff.selection_request_rev, requested);
}

#[test]
fn selecting_a_conflict_ends_the_stream_and_loads_it() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    assert!(repo(&state).diff_state.stream_scope.is_some());

    // From the stream's Resolve card: the merge tool takes the file.
    let effects = dispatch(
        &mut state,
        Msg::SelectConflictDiff {
            repo_id: REPO,
            path: PathBuf::from("b.rs"),
        },
    );

    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("b.rs")));
    assert_eq!(
        repo(&state).diff_state.stream_scope,
        None,
        "a conflict is never the stream's"
    );
    assert!(
        !effects.is_empty(),
        "the conflict's own loads are not withheld"
    );
}

#[test]
fn a_late_viewed_report_is_refused_once_the_stream_is_dismissed_or_elsewhere() {
    // Dismissed: the report was drawn before the stream closed.
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    dispatch(&mut state, Msg::ClearDiffSelection { repo_id: REPO });
    let effects = dispatch(
        &mut state,
        Msg::StreamViewedChanged {
            repo_id: REPO,
            target: unstaged("b.rs"),
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, None);
    assert_eq!(repo(&state).diff_state.stream_scope, None);

    // Elsewhere: the stream moved to the staged list meanwhile.
    let mut state = stream_state(DiffSelectionMode::Stream);
    let staged = DiffTarget::working_tree(PathBuf::from("c.rs"), DiffArea::Staged);
    select(&mut state, staged.clone());
    dispatch(
        &mut state,
        Msg::StreamViewedChanged {
            repo_id: REPO,
            target: unstaged("b.rs"),
        },
    );
    assert_eq!(repo(&state).diff_state.diff_target, Some(staged));
}

use super::*;
use crate::diff_session::DiffStreamMsg;
use crate::model::{DiffSelectionMode, StreamScope};
use gitcomet_core::domain::RepoStatus;

mod navigation;

const REPO: RepoId = RepoId(1);

fn modified(path: &str) -> FileStatus {
    FileStatus {
        path: PathBuf::from(path),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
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

fn dispatch(state: &mut AppState, msg: impl Into<Msg>) -> Vec<Effect> {
    reduce(
        &mut Default::default(),
        &AtomicU64::new(1),
        state,
        msg.into(),
    )
}

fn unstaged(path: &str) -> DiffTarget {
    DiffTarget::working_tree(PathBuf::from(path), DiffArea::Unstaged)
}

/// The stream reports `target` as viewed, from a frame that has seen the
/// latest selection request.
fn report_viewed(state: &mut AppState, target: DiffTarget) -> Vec<Effect> {
    let request = repo(state).diff_state.selection_request_rev;
    let lifetime = repo(state).lifetime();
    dispatch(
        state,
        DiffStreamMsg::Viewed {
            repo_id: REPO,
            target,
            lifetime,
            request,
        },
    )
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
        DiffStreamMsg::SetMode {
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
    let history = repo(&state).navigation.main_history.entries().len();

    let effects = report_viewed(&mut state, unstaged("b.rs"));

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let repo = repo(&state);
    assert_eq!(repo.diff_state.diff_target, Some(unstaged("b.rs")));
    assert_eq!(repo.diff_state.selection_request_rev, requested);
    assert_eq!(repo.navigation.main_history.entries().len(), history);

    let mut clicked = state.clone();
    select(&mut clicked, unstaged("a.rs"));
    assert_ne!(
        clicked.repos[0].diff_state.selection_request_rev, requested,
        "a click asks the stream to scroll"
    );
}

/// Scrolling onto a conflict's card never opens the resolver, and must not
/// leave the file viewed before it selected either: the pane's Stage would
/// then act on a file that is no longer the one on screen.
#[test]
fn a_viewed_conflict_card_leaves_the_stream_without_a_selected_file() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    state.repos[0].set_status(Loadable::Ready(Arc::new(RepoStatus {
        staged: Arc::default(),
        unstaged: Arc::new(vec![
            modified("a.rs"),
            FileStatus {
                path: PathBuf::from("conflicted.rs"),
                kind: FileStatusKind::Conflicted,
                conflict: None,
                submodule: None,
            },
        ]),
    })));
    select(&mut state, unstaged("a.rs"));

    let effects = report_viewed(&mut state, unstaged("conflicted.rs"));

    assert!(
        effects.is_empty(),
        "the resolver is not opened: {effects:?}"
    );
    let diff = &repo(&state).diff_state;
    assert_eq!(diff.diff_target, None, "no file is left to act on");
    assert_eq!(
        diff.stream_scope,
        Some(StreamScope::Worktree {
            area: DiffArea::Unstaged
        }),
        "the stream stays open"
    );

    // Scrolling on to a plain file selects it again.
    report_viewed(&mut state, unstaged("a.rs"));
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("a.rs")));
}

/// A file of another list is not a card of this stream: its report changes
/// nothing.
#[test]
fn a_viewed_report_for_another_lists_file_changes_nothing() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let before = repo(&state).diff_state.diff_state_rev;

    let staged = DiffTarget::working_tree(PathBuf::from("c.rs"), DiffArea::Staged);
    let effects = report_viewed(&mut state, staged);

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("a.rs")));
    assert_eq!(repo(&state).diff_state.diff_state_rev, before);
}

/// Two selections in one list have the same scope, so only the request tells
/// a report drawn before a click from one drawn after it. The stale one would
/// move the selection off the file the click asked for.
#[test]
fn a_viewed_report_drawn_before_the_latest_click_is_refused() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let seen = repo(&state).diff_state.selection_request_rev;
    let lifetime = repo(&state).lifetime();
    select(&mut state, unstaged("b.rs"));
    assert_ne!(repo(&state).diff_state.selection_request_rev, seen);

    let effects = dispatch(
        &mut state,
        DiffStreamMsg::Viewed {
            repo_id: REPO,
            target: unstaged("a.rs"),
            lifetime,
            request: seen,
        },
    );

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("b.rs")));
}

#[test]
fn an_empty_stream_cannot_close_a_new_selection_or_a_reloaded_list() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let empty = |state: &AppState| DiffStreamMsg::Empty {
        repo_id: REPO,
        lifetime: repo(state).lifetime(),
        request: repo(state).diff_state.selection_request_rev,
        status_rev: repo(state).status_rev,
    };
    let stale = empty(&state);
    select(&mut state, unstaged("b.rs"));
    dispatch(&mut state, stale);
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("b.rs")));

    let stale = empty(&state);
    state.repos[0].status_rev += 1;
    dispatch(&mut state, stale);
    assert_eq!(repo(&state).diff_state.diff_target, Some(unstaged("b.rs")));

    state.repos[0].set_status(Loadable::Ready(RepoStatus::default().into()));
    let current = empty(&state);
    dispatch(&mut state, current);
    assert!(repo(&state).diff_state.stream_scope.is_none());
}

/// A repo whose unstaged `vendor/lib` is a dirty submodule beside `a.rs`.
fn submodule_stream_state() -> AppState {
    let mut state = stream_state(DiffSelectionMode::Stream);
    state.repos[0].set_status(Loadable::Ready(Arc::new(RepoStatus {
        staged: Arc::default(),
        unstaged: Arc::new(vec![modified("a.rs"), modified("vendor/lib")]),
    })));
    state.repos[0].set_submodules(Loadable::Ready(vec![gitcomet_core::domain::Submodule {
        path: PathBuf::from("vendor/lib"),
        recorded_head: CommitId("1111111".into()),
        checked_out_head: None,
        status: gitcomet_core::domain::SubmoduleStatus::HeadMismatch,
        branch: None,
        url: None,
        nested: false,
        sync: None,
    }]));
    state
}

/// A section session has no summary load, so a submodule the stream owned
/// would lose its summary and the drill-down in it.
#[test]
fn a_submodule_is_the_single_file_views_and_loads_its_summary() {
    let mut state = submodule_stream_state();
    select(&mut state, unstaged("a.rs"));
    assert!(repo(&state).diff_state.stream_scope.is_some());

    let effects = select(&mut state, unstaged("vendor/lib"));

    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadSelectedDiff {
                load_submodule_summary: true,
                ..
            }
        )),
        "{effects:?}"
    );
}

/// Scrolling onto a submodule's card selects nothing, as a conflict's does.
#[test]
fn a_viewed_submodule_card_leaves_the_stream_without_a_selected_file() {
    let mut state = submodule_stream_state();
    select(&mut state, unstaged("a.rs"));

    let effects = report_viewed(&mut state, unstaged("vendor/lib"));

    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, None);
    assert!(repo(&state).diff_state.stream_scope.is_some());
}

/// A repo on disk whose unstaged `vendor/lib` only its `.git` marker shows
/// to be a submodule: the submodule list is not loaded.
fn marker_submodule_stream_state(mode: DiffSelectionMode) -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("vendor/lib")).unwrap();
    std::fs::write(dir.path().join("vendor/lib/.git"), "gitdir: elsewhere\n").unwrap();
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: dir.path().to_path_buf(),
        },
    );
    repo.set_open(Loadable::Ready(()));
    repo.set_status(Loadable::Ready(Arc::new(RepoStatus {
        staged: Arc::default(),
        unstaged: Arc::new(vec![modified("a.rs"), modified("vendor/lib")]),
    })));
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(REPO);
    state.diff_selection_mode = mode;
    (dir, state)
}

/// The loaded state does not always know a submodule; its `.git` marker
/// does, when it is selected. The stream must not own that one either.
#[test]
fn a_submodule_only_its_marker_reveals_is_the_single_file_views_too() {
    let (_dir, mut state) = marker_submodule_stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));

    let effects = select(&mut state, unstaged("vendor/lib"));

    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::LoadSelectedDiff {
                load_submodule_summary: true,
                ..
            }
        )),
        "{effects:?}"
    );
}

/// Turning the stream on over the summary of a submodule only its marker
/// revealed leaves the summary up: what is on screen says what it is.
#[test]
fn entering_stream_mode_leaves_a_marker_submodules_summary_alone() {
    let (_dir, mut state) = marker_submodule_stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("vendor/lib"));
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));

    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Stream,
        },
    );

    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));
}

/// Turning the stream on over a submodule's summary leaves the summary up.
#[test]
fn entering_stream_mode_leaves_a_submodule_summary_alone() {
    let mut state = submodule_stream_state();
    state.diff_selection_mode = DiffSelectionMode::Single;
    select(&mut state, unstaged("vendor/lib"));
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));

    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Stream,
        },
    );

    assert_eq!(repo(&state).diff_state.stream_scope, None);
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));
}

#[test]
fn the_viewed_report_is_refused_outside_stream_mode() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));

    let effects = report_viewed(&mut state, unstaged("b.rs"));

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
fn leaving_a_targetless_stream_marks_the_diff_changed() {
    let mut state = submodule_stream_state();
    select(&mut state, unstaged("a.rs"));
    report_viewed(&mut state, unstaged("vendor/lib"));
    let before = repo(&state).diff_state.diff_state_rev;
    assert!(repo(&state).diff_state.diff_target.is_none());
    assert!(repo(&state).diff_state.stream_scope.is_some());

    let effects = dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Single,
        },
    );

    assert_eq!(content_loads(&effects), 0);
    assert!(repo(&state).diff_state.stream_scope.is_none());
    assert_ne!(repo(&state).diff_state.diff_state_rev, before);
}

#[test]
fn leaving_stream_mode_loads_the_selected_file_once() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));

    let effects = dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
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
        DiffStreamMsg::SetMode {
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
    let effects = report_viewed(&mut state, unstaged("b.rs"));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(repo(&state).diff_state.diff_target, None);
    assert_eq!(repo(&state).diff_state.stream_scope, None);

    // Elsewhere: the stream moved to the staged list meanwhile.
    let mut state = stream_state(DiffSelectionMode::Stream);
    let staged = DiffTarget::working_tree(PathBuf::from("c.rs"), DiffArea::Staged);
    select(&mut state, staged.clone());
    report_viewed(&mut state, unstaged("b.rs"));
    assert_eq!(repo(&state).diff_state.diff_target, Some(staged));
}

/// A commit, reset or abort closes the diff; the stream showing it must end
/// with it, or it keeps the main pane and selects a file again.
#[test]
fn an_operation_that_closes_the_diff_ends_the_stream() {
    let finished = [
        (
            "merge abort",
            Msg::Internal(crate::msg::InternalMsg::RepoCommandFinished {
                repo_id: REPO,
                command: RepoCommandKind::MergeAbort,
                result: Ok(gitcomet_core::services::CommandOutput::default()),
            }),
        ),
        (
            "commit",
            Msg::Internal(crate::msg::InternalMsg::CommitFinished {
                shelve: None,
                repo_id: REPO,
                request: crate::model::CommitRequest {
                    push_plan: None,
                    message: "commit".to_string(),
                    amend: false,
                    push_after_commit: false,
                    hooks: gitcomet_core::services::GitHooks::Run,
                },
                result: Ok(gitcomet_core::services::CommitOperationOutcome::default()),
            }),
        ),
    ];
    for (name, msg) in finished {
        let mut state = stream_state(DiffSelectionMode::Stream);
        select(&mut state, unstaged("a.rs"));
        assert!(repo(&state).diff_state.stream_scope.is_some());

        dispatch(&mut state, msg);

        assert_eq!(repo(&state).diff_state.diff_target, None, "{name}");
        assert_eq!(repo(&state).diff_state.stream_scope, None, "{name}");
    }
}

/// The store switches tabs on its inline path, not through `reduce`: a
/// stream-owned selection must load nothing there either, or the file is
/// read twice, once for the selection and once for its section.
#[test]
fn returning_to_a_tab_the_stream_owns_loads_nothing() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let mut other = RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: "/tmp/stream-other".into(),
        },
    );
    other.set_open(Loadable::Ready(()));
    state.repos.push(other);
    state.active_repo = Some(RepoId(2));

    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    fill_set_active_repo_inline(&Default::default(), &mut state, REPO, false, &mut effects);

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    let diff = &repo(&state).diff_state;
    assert!(diff.stream_scope.is_some());
    assert!(matches!(diff.diff, Loadable::NotLoaded));
    assert!(!matches!(diff.text_attributes, Loadable::Loading));
}

/// Turning the stream on hands over a file the selection already loaded: a
/// section loads its own copy, so the selection's goes, and a read still
/// running for it lands nowhere.
#[test]
fn entering_stream_mode_releases_the_selections_content() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));
    let patch = || gitcomet_core::domain::Diff {
        target: unstaged("a.rs"),
        lines: vec![],
    };
    state.repos[0].diff_state.diff = Loadable::Ready(Arc::new(patch()));
    state.repos[0].diff_state.diff_file = Loadable::Loading;

    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Stream,
        },
    );
    assert!(
        matches!(repo(&state).diff_state.diff, Loadable::NotLoaded),
        "the loaded patch is released"
    );
    assert!(matches!(
        repo(&state).diff_state.diff_file,
        Loadable::NotLoaded
    ));

    // The single-file reads that were running complete afterwards.
    dispatch(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::DiffLoaded {
            repo_id: REPO,
            target: unstaged("a.rs"),
            result: Ok(patch()),
        }),
    );
    dispatch(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::DiffFileLoaded {
            repo_id: REPO,
            target: unstaged("a.rs"),
            result: Ok(None),
        }),
    );
    assert!(
        matches!(repo(&state).diff_state.diff, Loadable::NotLoaded),
        "a superseded patch read is dropped"
    );
    assert!(
        matches!(repo(&state).diff_state.diff_file, Loadable::NotLoaded),
        "a superseded file read is dropped"
    );
}

/// The positive control for the drop above: outside the stream the same
/// completions land.
#[test]
fn a_single_file_selection_keeps_the_content_its_reads_bring() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));

    dispatch(
        &mut state,
        Msg::Internal(crate::msg::InternalMsg::DiffLoaded {
            repo_id: REPO,
            target: unstaged("a.rs"),
            result: Ok(gitcomet_core::domain::Diff {
                target: unstaged("a.rs"),
                lines: vec![],
            }),
        }),
    );

    assert!(matches!(repo(&state).diff_state.diff, Loadable::Ready(_)));
}

/// A tab switch drops the commit's details, and with them the list a commit
/// stream walks. The retained diff goes back to the single-file view, which
/// loads it; a stream over a list that is gone would show no files.
#[test]
fn returning_to_a_tab_hands_a_commit_diff_back_to_the_single_file_view() {
    let commit = CommitId("c0ffee".into());
    let mut state = stream_state(DiffSelectionMode::Stream);
    state.repos[0].set_commit_details(Loadable::Ready(Arc::new(
        gitcomet_core::domain::CommitDetails {
            id: commit.clone(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            authored_at_unix: 0,
            committed_at: String::new(),
            committed_at_unix: 0,
            parent_ids: Vec::new(),
            files: vec![gitcomet_core::domain::CommitFileChange::new(
                PathBuf::from("a.rs"),
                FileStatusKind::Modified,
            )],
        },
    )));
    let target = DiffTarget::commit(commit.clone(), PathBuf::from("a.rs"));
    select(&mut state, target.clone());
    assert_eq!(
        repo(&state).diff_state.stream_scope,
        Some(StreamScope::Commit { commit_id: commit })
    );
    let mut other = RepoState::new_opening(
        RepoId(2),
        RepoSpec {
            workdir: "/tmp/stream-other".into(),
        },
    );
    other.set_open(Loadable::Ready(()));
    state.repos.push(other);
    state.active_repo = Some(RepoId(2));

    let mut effects = crate::store::reducer::SetActiveRepoEffects::new();
    fill_set_active_repo_inline(&Default::default(), &mut state, REPO, false, &mut effects);

    let diff = &repo(&state).diff_state;
    assert_eq!(diff.diff_target, Some(target));
    assert_eq!(diff.stream_scope, None);
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::LoadSelectedDiff { .. }))
            .count(),
        1,
        "{effects:?}"
    );
}

fn koi8() -> gitcomet_core::text_format::TextOverride {
    gitcomet_core::text_format::TextOverride {
        encoding: gitcomet_core::text_format::TextEncoding::from_label("koi8-r"),
        ..Default::default()
    }
}

/// The encodings the stream's session reads are asked to decode with.
fn session_encodings(
    effects: &[Effect],
    view: crate::diff_session::DiffViewId,
) -> Vec<Option<gitcomet_core::text_format::TextEncoding>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::DiffSession(work) if work.view == view => match &work.work {
                crate::diff_session::DiffSessionWork::Content { encoding, .. } => Some(*encoding),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn open_section(
    state: &mut AppState,
    path: &str,
) -> (crate::diff_session::DiffViewId, Vec<Effect>) {
    open_section_owned_by(state, path, crate::diff_session::StreamOwner::Selection)
}

fn open_section_owned_by(
    state: &mut AppState,
    path: &str,
    owner: crate::diff_session::StreamOwner,
) -> (crate::diff_session::DiffViewId, Vec<Effect>) {
    let view = crate::diff_session::DiffViewId::next();
    let lifetime = repo(state).lifetime();
    let effects = dispatch(
        state,
        DiffStreamMsg::Window {
            repo_id: REPO,
            lifetime,
            owner,
            open: vec![(view, unstaged(path))],
            close: Vec::new(),
        },
    );
    (view, effects)
}

#[test]
fn partial_changes_refresh_live_and_loading_sections_without_watcher_events() {
    use crate::diff_session::{DiffSessionContent, DiffSessionMsg};
    use crate::msg::{InternalMsg, RepoCommandKind};
    use gitcomet_core::domain::Diff;

    for command in [
        RepoCommandKind::StageHunk,
        RepoCommandKind::UnstageHunk,
        RepoCommandKind::ApplyWorktreePatch { reverse: true },
    ] {
        let mut state = stream_state(DiffSelectionMode::Stream);
        select(&mut state, unstaged("a.rs"));
        let (live, _) = open_section(&mut state, "a.rs");
        let (loading, _) = open_section(&mut state, "b.rs");
        let lifetime = repo(&state).lifetime();
        let generation = repo(&state).diff_sessions[&live].generation;
        for content in [
            DiffSessionContent::Attributes(Ok(Default::default())),
            DiffSessionContent::FileText(Ok(None)),
            DiffSessionContent::Patch(Ok(Diff::from_unified(
                unstaged("a.rs"),
                "diff --git a/a.rs b/a.rs\n",
            ))),
        ] {
            dispatch(
                &mut state,
                Msg::DiffSession(DiffSessionMsg::Loaded {
                    repo_id: REPO,
                    view: live,
                    lifetime,
                    generation,
                    content,
                }),
            );
        }
        assert!(!repo(&state).diff_sessions[&live].is_loading());
        report_viewed(&mut state, unstaged("b.rs"));
        let before = (
            repo(&state).diff_base_rev,
            repo(&state).local_worktree_write_rev,
        );
        let effects = dispatch(
            &mut state,
            Msg::Internal(InternalMsg::RepoCommandFinished {
                repo_id: REPO,
                command,
                result: Ok(Default::default()),
            }),
        );

        assert_eq!(content_loads(&effects), 0);
        assert_eq!(session_encodings(&effects, live), vec![None], "{effects:?}");
        let repo = repo(&state);
        assert!(repo.diff_sessions[&live].diff_reload_in_flight);
        assert!(repo.diff_sessions[&loading].refresh_queued);
        assert_ne!((repo.diff_base_rev, repo.local_worktree_write_rev), before);
    }
}

/// The user's encoding for the selected file is the repository's; a section
/// opened for that file must read with it, not with the default again.
#[test]
fn a_section_opened_for_the_selected_file_reads_it_with_its_encoding_override() {
    let mut state = stream_state(DiffSelectionMode::Single);
    select(&mut state, unstaged("a.rs"));
    dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );
    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Stream,
        },
    );

    let (selected, effects) = open_section(&mut state, "a.rs");
    assert_eq!(session_encodings(&effects, selected), vec![koi8().encoding]);
    assert_eq!(
        repo(&state).diff_sessions[&selected].text_override_for(Path::new("a.rs")),
        Some(koi8())
    );

    // Another file's section reads with its own defaults.
    let (other, effects) = open_section(&mut state, "b.rs");
    assert_eq!(session_encodings(&effects, other), vec![None]);
}

/// A new encoding for the selected file reloads the section that shows it:
/// the selection itself loads nothing while the stream owns it.
#[test]
fn an_encoding_override_reaches_the_section_showing_the_selected_file() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let (selected, _) = open_section(&mut state, "a.rs");
    let (other, _) = open_section(&mut state, "b.rs");

    let effects = dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );

    assert_eq!(content_loads(&effects), 0, "{effects:?}");
    assert_eq!(session_encodings(&effects, selected), vec![koi8().encoding]);
    assert_eq!(session_encodings(&effects, other), Vec::new());
}

/// The section keeps the override while the selection is elsewhere; coming
/// back to its file, the selection names the encoding the section shows.
#[test]
fn reselecting_a_file_takes_back_the_override_its_section_reads_with() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    open_section(&mut state, "a.rs");
    dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );

    report_viewed(&mut state, unstaged("b.rs"));
    assert_eq!(repo(&state).diff_state.text_override, None);

    report_viewed(&mut state, unstaged("a.rs"));
    assert_eq!(
        repo(&state).diff_state.text_override_for(Path::new("a.rs")),
        Some(koi8())
    );
}

#[test]
fn a_bound_sections_tab_size_survives_unloading_and_can_be_cleared() {
    use crate::diff_session::DiffSessionMsg;
    use gitcomet_core::text_format::TextOverride;

    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let (a, _) = open_section(&mut state, "a.rs");
    let (pane, _) = open_pane_session(&mut state, "a.rs");
    let lifetime = repo(&state).lifetime();
    let path = Path::new("a.rs");
    let set = |view, value| {
        Msg::DiffSession(DiffSessionMsg::SetTextOverride {
            repo_id: REPO,
            lifetime,
            view,
            path: path.into(),
            value,
        })
    };
    let close = |view| DiffStreamMsg::Window {
        repo_id: REPO,
        lifetime,
        owner: crate::diff_session::StreamOwner::Selection,
        open: Vec::new(),
        close: vec![view],
    };
    let tabs = TextOverride {
        tab_size: Some(8),
        ..Default::default()
    };
    let effects = dispatch(&mut state, set(a, tabs));
    assert!(session_encodings(&effects, a).is_empty());
    assert_eq!(repo(&state).diff_state.text_override_for(path), Some(tabs));
    assert_eq!(repo(&state).diff_sessions[&pane].text_override, None);
    report_viewed(&mut state, unstaged("b.rs"));
    dispatch(&mut state, close(a));
    let (reopened, _) = open_section(&mut state, "a.rs");
    assert_eq!(
        repo(&state).diff_sessions[&reopened].text_override_for(path),
        Some(tabs)
    );
    dispatch(&mut state, set(reopened, TextOverride::default()));
    assert_eq!(repo(&state).diff_state.text_override, None);
    dispatch(&mut state, close(reopened));
    let (cleared, _) = open_section(&mut state, "a.rs");
    assert_eq!(repo(&state).diff_sessions[&cleared].text_override, None);
}

#[test]
fn overrides_follow_the_file_across_unloading_and_end_with_the_stream() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let (a, _) = open_section(&mut state, "a.rs");
    dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );
    report_viewed(&mut state, unstaged("b.rs"));
    let lifetime = repo(&state).lifetime();
    dispatch(
        &mut state,
        DiffStreamMsg::Window {
            repo_id: REPO,
            lifetime,
            owner: crate::diff_session::StreamOwner::Selection,
            open: Vec::new(),
            close: vec![a],
        },
    );
    assert!(!repo(&state).diff_sessions.contains_key(&a));
    let (reopened, effects) = open_section(&mut state, "a.rs");
    assert_eq!(session_encodings(&effects, reopened), vec![koi8().encoding]);
    assert_eq!(repo(&state).diff_state.text_override, None);
    report_viewed(&mut state, unstaged("a.rs"));
    assert_eq!(
        repo(&state).diff_state.text_override_for(Path::new("a.rs")),
        Some(koi8())
    );
    report_viewed(&mut state, unstaged("b.rs"));
    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Single,
        },
    );
    dispatch(
        &mut state,
        DiffStreamMsg::SetMode {
            mode: DiffSelectionMode::Stream,
        },
    );
    let (fresh, effects) = open_section(&mut state, "a.rs");
    assert_eq!(session_encodings(&effects, fresh), vec![None]);
}

/// An extension-hosted diff pane's session for `path`, as its pane opens it.
fn open_pane_session(
    state: &mut AppState,
    path: &str,
) -> (crate::diff_session::DiffViewId, Vec<Effect>) {
    let view = crate::diff_session::DiffViewId::next();
    let lifetime = repo(state).lifetime();
    let effects = dispatch(
        state,
        Msg::DiffSession(crate::diff_session::DiffSessionMsg::Open {
            repo_id: REPO,
            lifetime,
            view,
            target: unstaged(path),
            request: Some(1),
        }),
    );
    (view, effects)
}

/// A hosted pane's own encoding for a file is not the stream's: selecting
/// that file in the stream leaves the selection on its defaults.
#[test]
fn reselecting_a_file_ignores_a_hosted_panes_override_for_it() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("b.rs"));
    let (pane, _) = open_pane_session(&mut state, "a.rs");
    let lifetime = repo(&state).lifetime();
    dispatch(
        &mut state,
        Msg::DiffSession(crate::diff_session::DiffSessionMsg::SetTextOverride {
            repo_id: REPO,
            lifetime,
            view: pane,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        }),
    );

    report_viewed(&mut state, unstaged("a.rs"));

    assert_eq!(repo(&state).diff_state.text_override, None);
}

/// An encoding set on the stream's selected file reaches the stream's own
/// sections only; a hosted pane showing the same file keeps reading its way.
#[test]
fn an_encoding_override_leaves_a_hosted_panes_session_alone() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    let (section, _) = open_section(&mut state, "a.rs");
    let (pane, _) = open_pane_session(&mut state, "a.rs");

    let effects = dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );

    assert_eq!(session_encodings(&effects, section), vec![koi8().encoding]);
    assert_eq!(session_encodings(&effects, pane), Vec::new());
    assert_eq!(repo(&state).diff_sessions[&pane].text_override, None);
}

/// A hosted pane opening the stream's selected file reads it with its own
/// defaults, not with the stream's override.
#[test]
fn a_hosted_pane_opening_the_selected_file_reads_with_its_defaults() {
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );

    let (pane, effects) = open_pane_session(&mut state, "a.rs");

    assert_eq!(session_encodings(&effects, pane), vec![None]);
    assert_eq!(repo(&state).diff_sessions[&pane].text_override, None);
}

#[test]
fn a_hosted_panes_stream_section_keeps_its_text_override_apart_from_the_selections() {
    use crate::diff_session::StreamOwner;
    let mut state = stream_state(DiffSelectionMode::Stream);
    select(&mut state, unstaged("a.rs"));
    dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        },
    );

    let (hosted, effects) = open_section_owned_by(&mut state, "a.rs", StreamOwner::HostedPane);
    assert_eq!(session_encodings(&effects, hosted), vec![None]);
    assert_eq!(repo(&state).diff_sessions[&hosted].text_override, None);

    let tabs = gitcomet_core::text_format::TextOverride {
        tab_size: Some(8),
        ..Default::default()
    };
    let effects = dispatch(
        &mut state,
        Msg::SetTextOverride {
            repo_id: REPO,
            path: PathBuf::from("a.rs"),
            value: tabs,
        },
    );
    assert_eq!(session_encodings(&effects, hosted), Vec::new());
    assert_eq!(repo(&state).diff_sessions[&hosted].text_override, None);

    let lifetime = repo(&state).lifetime();
    let effects = dispatch(
        &mut state,
        Msg::DiffSession(crate::diff_session::DiffSessionMsg::SetTextOverride {
            repo_id: REPO,
            lifetime,
            view: hosted,
            path: PathBuf::from("a.rs"),
            value: koi8(),
        }),
    );
    assert_eq!(session_encodings(&effects, hosted), vec![koi8().encoding]);
    assert_eq!(
        repo(&state).diff_sessions[&hosted].text_override_for(Path::new("a.rs")),
        Some(koi8())
    );
    assert_eq!(
        repo(&state).diff_state.text_override_for(Path::new("a.rs")),
        Some(tabs),
        "the selection's override is not the hosted section's"
    );
}

/// An index change can rewrite a diff while its status entry and line
/// counts stay as they were, and names no path. The revision is the only
/// thing a view that counted the old diff's rows can follow.
#[test]
fn an_index_or_git_state_change_moves_its_revision_and_a_worktree_edit_does_not() {
    use crate::msg::RepoExternalChange;
    let changed = |state: &mut AppState, change: RepoExternalChange| {
        dispatch(
            state,
            Msg::RepoExternallyChanged {
                repo_id: REPO,
                change,
            },
        );
        repo(state).diff_base_rev
    };
    let mut state = stream_state(DiffSelectionMode::Stream);
    let start = repo(&state).diff_base_rev;

    assert_eq!(changed(&mut state, RepoExternalChange::Worktree), start);
    let after_index = changed(&mut state, RepoExternalChange::Index);
    assert_ne!(after_index, start);
    let after_head = changed(&mut state, RepoExternalChange::GitState);
    assert_ne!(after_head, after_index);
    let attributes = RepoExternalChange {
        text_attributes: true,
        paths: crate::msg::ChangedPaths::none(),
        ..RepoExternalChange::worktree()
    };
    assert_ne!(changed(&mut state, attributes), after_head);
}

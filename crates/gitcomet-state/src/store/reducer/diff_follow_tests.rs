use super::*;
use crate::model::{AppState, RepoState};
use crate::model::{DiffFollowRow, DiffFollowStage, DiffFollowTarget, PendingDiffFollow};
use crate::msg::InternalMsg;
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{
    CommitDetails, CommitFileChange, CommitId, DiffArea, DiffPreviewTextSide, DiffTarget,
    FileSource, FileStatusKind, RepoSpec,
};
use gitcomet_core::process::{GitExecutableAvailability, GitExecutablePreference, GitRuntimeState};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

mod folder;

const REPO: RepoId = RepoId(1);

fn available_state_with_repo() -> AppState {
    let mut state = AppState {
        git_runtime: GitRuntimeState {
            preference: GitExecutablePreference::SystemPath,
            availability: GitExecutableAvailability::Available {
                version_output: "git version 2.0.0".to_string(),
            },
        },
        ..Default::default()
    };
    state.repos.push(RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: PathBuf::from("/tmp/repo"),
        },
    ));
    state.active_repo = Some(REPO);
    state
}

fn dispatch(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let mut repos: RepositoryRuntimes = Default::default();
    let id_alloc = AtomicU64::new(99);
    reduce(&mut repos, &id_alloc, state, msg)
}

fn repo(state: &AppState) -> &RepoState {
    state.repos.iter().find(|r| r.id == REPO).unwrap()
}

fn id(name: &str) -> CommitId {
    CommitId(name.into())
}

fn change(path: &str) -> CommitFileChange {
    CommitFileChange::new(PathBuf::from(path), FileStatusKind::Modified)
}

fn renamed(from: &str, to: &str) -> CommitFileChange {
    let mut change = CommitFileChange::new(PathBuf::from(to), FileStatusKind::Renamed);
    change.old_path = Some(PathBuf::from(from));
    change
}

fn details(commit: &CommitId, files: Vec<CommitFileChange>) -> CommitDetails {
    CommitDetails {
        id: commit.clone(),
        message: "message".to_string(),
        author_name: String::new(),
        author_email: String::new(),
        authored_at_unix: 0,
        committed_at: "now".to_string(),
        committed_at_unix: 0,
        parent_ids: Vec::new(),
        files,
    }
}

fn select(state: &mut AppState, commit: &CommitId) -> Vec<Effect> {
    dispatch(
        state,
        Msg::SelectCommit {
            request_id: None,
            repo_id: REPO,
            commit_id: commit.clone(),
        },
    )
}

fn details_loaded(
    state: &mut AppState,
    commit: &CommitId,
    files: Vec<CommitFileChange>,
) -> Vec<Effect> {
    dispatch(
        state,
        Msg::Internal(InternalMsg::CommitDetailsLoaded {
            repo_id: REPO,
            commit_id: commit.clone(),
            result: Ok(details(commit, files)),
        }),
    )
}

fn open_diff(state: &mut AppState, target: DiffTarget) {
    dispatch(
        state,
        Msg::SelectDiff {
            repo_id: REPO,
            target,
        },
    );
}

fn commit_diff(commit: &CommitId, path: &str) -> DiffTarget {
    DiffTarget::commit(commit.clone(), PathBuf::from(path))
}

fn showing(state: &mut AppState, a: &CommitId, path: &str) {
    select(state, a);
    details_loaded(state, a, vec![change(path)]);
    open_diff(state, commit_diff(a, path));
}

fn shown(state: &AppState) -> Option<&DiffTarget> {
    repo(state).diff_state.diff_target.as_ref()
}

fn loads_selected_diff(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::LoadSelectedDiff { .. }))
}

#[test]
fn the_open_diff_follows_to_the_same_file_in_the_next_commit() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");

    select(&mut state, &b);
    assert_eq!(
        shown(&state),
        Some(&commit_diff(&a, "src/foo.rs")),
        "the diff waits for the next commit's file list"
    );

    let effects = details_loaded(
        &mut state,
        &b,
        vec![change("README.md"), change("src/foo.rs")],
    );
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/foo.rs")));
    assert!(loads_selected_diff(&effects));
    assert_eq!(repo(&state).history_state.pending_diff_follow, None);
}

#[test]
fn a_stale_stream_report_cannot_cancel_following_a_rename_to_another_commit() {
    use crate::diff_session::DiffStreamMsg;
    use crate::model::{DiffSelectionMode, StreamScope};

    let mut state = available_state_with_repo();
    state.diff_selection_mode = DiffSelectionMode::Stream;
    let (a, b) = (id("a"), id("b"));
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![change("first.rs"), change("old.rs")]);
    open_diff(&mut state, commit_diff(&a, "first.rs"));
    let late_report = DiffStreamMsg::Viewed {
        repo_id: REPO,
        lifetime: repo(&state).lifetime(),
        target: commit_diff(&a, "first.rs"),
        request: repo(&state).diff_state.selection_request_rev,
    };
    open_diff(&mut state, commit_diff(&a, "old.rs"));
    select(&mut state, &b);
    dispatch(&mut state, late_report.into());
    let effects = details_loaded(&mut state, &b, vec![renamed("old.rs", "new.rs")]);
    assert_eq!(
        shown(&state),
        Some(&commit_diff(&b, "new.rs").with_old_path(Some("old.rs".into())))
    );
    assert_eq!(
        repo(&state).diff_state.stream_scope,
        Some(StreamScope::Commit { commit_id: b })
    );
    assert!(
        !loads_selected_diff(&effects),
        "the stream loads its own files"
    );
}

fn old_path(target: Option<&DiffTarget>) -> Option<&std::path::Path> {
    match target {
        Some(DiffTarget::Commit { old_path, .. }) => old_path.as_deref(),
        _ => None,
    }
}

fn pending(state: &AppState) -> Option<&PendingDiffFollow> {
    repo(state).history_state.pending_diff_follow.as_ref()
}

fn diff_rev(state: &AppState) -> u64 {
    repo(state).diff_state.diff_target_rev
}

fn first_row(
    state: &mut AppState,
    commit: &CommitId,
    diff_target_rev: u64,
    row: Option<&str>,
) -> Vec<Effect> {
    dispatch(
        state,
        Msg::FollowDiffToFirstRow {
            repo_id: REPO,
            commit_id: commit.clone(),
            diff_target_rev,
            target: DiffFollowTarget::SameFile,
            first_row: row.map(|path| DiffFollowRow {
                path: PathBuf::from(path),
                old_path: None,
            }),
        },
    )
}

fn answer_first_row(state: &mut AppState, commit: &CommitId, row: Option<&str>) -> Vec<Effect> {
    let rev = diff_rev(state);
    first_row(state, commit, rev, row)
}

fn count_selected_diff_loads(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::LoadSelectedDiff { .. }))
        .count()
}

#[test]
fn the_open_diff_follows_a_rename_in_either_direction() {
    let mut state = available_state_with_repo();
    let (a, older, newer) = (id("a"), id("older"), id("newer"));
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![renamed("old.rs", "new.rs")]);
    open_diff(
        &mut state,
        commit_diff(&a, "new.rs").with_old_path(Some(PathBuf::from("old.rs"))),
    );

    select(&mut state, &older);
    details_loaded(&mut state, &older, vec![change("old.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&older, "old.rs")));

    open_diff(
        &mut state,
        commit_diff(&a, "new.rs").with_old_path(Some(PathBuf::from("old.rs"))),
    );
    select(&mut state, &newer);
    details_loaded(&mut state, &newer, vec![renamed("new.rs", "newest.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&newer, "newest.rs")));
    assert_eq!(
        old_path(shown(&state)),
        Some(std::path::Path::new("new.rs"))
    );
}

#[test]
fn without_the_open_file_the_details_pane_names_the_first_row() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");

    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("z.rs"), change("bar.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    let rev = diff_rev(&state);
    assert_eq!(
        pending(&state),
        Some(&PendingDiffFollow {
            commit_id: b.clone(),
            diff_target_rev: rev,
            stage: DiffFollowStage::AwaitingFirstRow,
            target: DiffFollowTarget::SameFile,
        })
    );

    let effects = first_row(&mut state, &b, rev, Some("bar.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "bar.rs")));
    assert!(loads_selected_diff(&effects));
    assert_eq!(pending(&state), None);
}

#[test]
fn a_stale_first_row_answer_changes_nothing() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    let rev = diff_rev(&state);

    first_row(&mut state, &b, rev, Some("bar.rs"));
    assert_eq!(
        shown(&state),
        Some(&commit_diff(&a, "src/foo.rs")),
        "an answer before b's details is not for b's rows"
    );

    details_loaded(&mut state, &b, vec![change("bar.rs")]);
    first_row(&mut state, &a, rev, Some("bar.rs"));
    first_row(&mut state, &b, rev + 1, Some("bar.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    assert_eq!(
        pending(&state).map(|pending| pending.stage),
        Some(DiffFollowStage::AwaitingFirstRow),
        "a mismatched answer leaves the follow for the right one"
    );

    first_row(&mut state, &b, rev, Some("bar.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "bar.rs")));
}

#[test]
fn an_empty_first_row_answer_keeps_the_diff() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    details_loaded(&mut state, &b, Vec::new());

    let effects = answer_first_row(&mut state, &b, None);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    assert!(!loads_selected_diff(&effects));
    assert_eq!(pending(&state), None);
}

#[test]
fn selecting_the_commit_the_diff_shows_arms_nothing() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);

    let effects = select(&mut state, &a);
    assert_eq!(pending(&state), None);
    assert!(!loads_selected_diff(&effects));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
}

#[test]
fn a_reveal_of_the_shown_commit_reloads_nothing() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("bar.rs")]);
    answer_first_row(&mut state, &b, None);
    repo_mut(&mut state).history_state.reveal_target = Some(a.clone());

    let effects = reveal_resolved(&mut state, &a, vec![change("src/foo.rs")]);
    assert_eq!(
        repo(&state).history_state.selected_commit.as_ref(),
        Some(&a)
    );
    assert!(!loads_selected_diff(&effects));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
}

#[test]
fn a_reveal_follows_at_once_with_the_details_it_resolved() {
    let mut state = available_state_with_repo();
    let (a, c) = (id("a"), id("c"));
    showing(&mut state, &a, "src/foo.rs");
    repo_mut(&mut state).history_state.reveal_target = Some(c.clone());

    let effects = reveal_resolved(&mut state, &c, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&c, "src/foo.rs")));
    assert_eq!(count_selected_diff_loads(&effects), 1);
    assert_eq!(pending(&state), None);
}

#[test]
fn working_tree_diffs_and_content_previews_never_follow() {
    let mut state = available_state_with_repo();
    let (a, b, c) = (id("a"), id("b"), id("c"));
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![change("src/foo.rs")]);
    let working_tree = DiffTarget::working_tree(PathBuf::from("src/foo.rs"), DiffArea::Unstaged);
    open_diff(&mut state, working_tree.clone());

    select(&mut state, &b);
    assert_eq!(pending(&state), None);
    details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&working_tree));

    dispatch(
        &mut state,
        Msg::OpenFileContent {
            repo_id: REPO,
            source: FileSource::Commit(b.clone()),
            path: PathBuf::from("src/foo.rs"),
        },
    );
    assert!(repo(&state).diff_state.content_preview);
    select(&mut state, &c);
    assert_eq!(pending(&state), None);
}

#[test]
fn opening_a_diff_before_the_details_arrive_drops_the_follow() {
    let mut state = available_state_with_repo();
    let (a, b, c) = (id("a"), id("b"), id("c"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    open_diff(&mut state, commit_diff(&b, "bar.rs"));

    let effects = details_loaded(&mut state, &b, vec![change("bar.rs"), change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&b, "bar.rs")));
    assert!(
        !loads_selected_diff(&effects),
        "the diff the user opened is not reloaded"
    );
    assert_eq!(pending(&state), None);

    let working_tree = DiffTarget::working_tree(PathBuf::from("bar.rs"), DiffArea::Unstaged);
    select(&mut state, &c);
    open_diff(&mut state, working_tree.clone());
    details_loaded(&mut state, &c, vec![change("z.rs")]);
    assert_eq!(pending(&state), None, "no first-row answer may replace it");
    assert_eq!(shown(&state), Some(&working_tree));
}

#[test]
fn reopening_the_same_diff_overrides_an_earlier_commit_selection() {
    for awaiting_row in [false, true] {
        let mut state = available_state_with_repo();
        let (a, b) = (id("a"), id("b"));
        showing(&mut state, &a, "src/foo.rs");
        select(&mut state, &b);
        if awaiting_row {
            details_loaded(&mut state, &b, vec![change("bar.rs")]);
        }
        let target = commit_diff(&a, "src/foo.rs");
        open_diff(&mut state, target.clone());
        let effects = if awaiting_row {
            answer_first_row(&mut state, &b, Some("bar.rs"))
        } else {
            details_loaded(&mut state, &b, vec![change("src/foo.rs")])
        };
        assert_eq!(shown(&state), Some(&target));
        assert!(!loads_selected_diff(&effects));
        assert_eq!(pending(&state), None);
    }
}

#[test]
fn a_burst_of_selections_settles_on_the_last_commit() {
    let mut state = available_state_with_repo();
    let (a, b, c) = (id("a"), id("b"), id("c"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    select(&mut state, &c);

    details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    details_loaded(&mut state, &c, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&c, "src/foo.rs")));
}

#[test]
fn a_follow_does_not_also_reload_the_diff_it_replaces() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    select(&mut state, &a);
    details_loaded(
        &mut state,
        &a,
        vec![CommitFileChange::new(
            PathBuf::from("src/foo.rs"),
            FileStatusKind::Added,
        )],
    );
    open_diff(&mut state, commit_diff(&a, "src/foo.rs"));
    select(&mut state, &b);

    let effects = details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(count_selected_diff_loads(&effects), 1);
    let replaced = commit_diff(&a, "src/foo.rs");
    assert!(
        !effects
            .iter()
            .any(|effect| reload_target(effect) == Some(&replaced)),
        "an Added file's one-sided plan changes with the details, but the follow replaces it: {effects:?}"
    );
}

/// Details of a commit the diff does not show say nothing about how to load
/// it. An Added file's diff was re-planned as a patch and reloaded while it
/// waited for the next commit's first row, or kept that plan with no row.
#[test]
fn details_without_the_open_file_keep_its_load_plan() {
    for next_files in [vec![change("bar.rs")], Vec::new()] {
        let mut state = available_state_with_repo();
        let (a, b) = (id("a"), id("b"));
        select(&mut state, &a);
        details_loaded(
            &mut state,
            &a,
            vec![CommitFileChange::new(
                PathBuf::from("src/foo.rs"),
                FileStatusKind::Added,
            )],
        );
        let open = commit_diff(&a, "src/foo.rs");
        open_diff(&mut state, open.clone());
        assert!(
            matches!(repo(&state).diff_state.diff, Loadable::NotLoaded),
            "an Added file loads no patch"
        );
        select(&mut state, &b);

        let effects = details_loaded(&mut state, &b, next_files.clone());
        assert!(
            !effects
                .iter()
                .any(|effect| reload_target(effect) == Some(&open)),
            "{next_files:?}: b's details do not reload a's diff: {effects:?}"
        );
        assert!(
            matches!(repo(&state).diff_state.diff, Loadable::NotLoaded),
            "{next_files:?}: a's diff keeps its one-sided plan"
        );
        if next_files.is_empty() {
            answer_first_row(&mut state, &b, None);
            assert_eq!(shown(&state), Some(&open));
            assert!(matches!(repo(&state).diff_state.diff, Loadable::NotLoaded));
        }
        let preview = |side| {
            Msg::Internal(InternalMsg::DiffPreviewTextFileLoaded {
                repo_id: REPO,
                target: open.clone(),
                side,
                result: Ok(None),
            })
        };
        dispatch(&mut state, preview(DiffPreviewTextSide::Old));
        assert!(matches!(
            repo(&state).diff_state.diff_preview_text_file,
            Loadable::Loading
        ));
        dispatch(&mut state, preview(DiffPreviewTextSide::New));
        assert!(matches!(
            repo(&state).diff_state.diff_preview_text_file,
            Loadable::Ready(None)
        ));
    }
}

#[test]
fn the_open_submodule_can_finish_after_an_empty_commit_is_selected() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    let mut submodule = change("vendor");
    submodule.is_submodule = true;
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![submodule]);
    let open = commit_diff(&a, "vendor");
    open_diff(&mut state, open.clone());
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Loading
    ));
    select(&mut state, &b);
    details_loaded(&mut state, &b, Vec::new());
    answer_first_row(&mut state, &b, None);
    dispatch(
        &mut state,
        Msg::Internal(InternalMsg::SubmoduleSummaryLoaded {
            repo_id: REPO,
            target: open,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("missing submodule".to_string()),
            )),
        }),
    );
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::Error(_)
    ));
    open_diff(&mut state, commit_diff(&a, "other.rs"));
    assert!(matches!(
        repo(&state).diff_state.submodule_summary,
        Loadable::NotLoaded
    ));
    assert!(matches!(repo(&state).diff_state.diff, Loadable::Loading));
}

fn reload_target(effect: &Effect) -> Option<&DiffTarget> {
    match effect {
        Effect::LoadDiff { target, .. }
        | Effect::LoadDiffFile { target, .. }
        | Effect::LoadDiffFileImage { target, .. }
        | Effect::LoadDiffPreviewTextFile { target, .. }
        | Effect::LoadSubmoduleSummary { target, .. } => Some(target),
        _ => None,
    }
}

#[test]
fn back_returns_to_the_previous_commit_and_its_diff_in_one_press() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/foo.rs")));

    test_support::global_nav_step(&mut state, REPO, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state).history_state.selected_commit.as_ref(),
        Some(&a)
    );
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
}

#[test]
fn back_replay_keeps_the_diff_its_snapshot_holds() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![change("x.rs"), change("z.rs")]);
    open_diff(&mut state, commit_diff(&a, "z.rs"));
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("x.rs")]);
    answer_first_row(&mut state, &b, Some("x.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "x.rs")));

    test_support::global_nav_step(&mut state, REPO, crate::model::ViewNavDir::Back);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "z.rs")));
    let effects = details_loaded(&mut state, &a, vec![change("x.rs"), change("z.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "z.rs")));
    assert!(
        !loads_selected_diff(&effects),
        "the replayed diff is not followed again"
    );
    assert_eq!(pending(&state), None);
}

#[test]
fn a_follow_settles_on_its_own_repo_after_a_tab_switch() {
    let mut state = available_state_with_repo();
    let other = RepoId(2);
    state.repos.push(RepoState::new_opening(
        other,
        RepoSpec {
            workdir: PathBuf::from("/tmp/other"),
        },
    ));
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    state.active_repo = Some(other);

    details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/foo.rs")));
    let other_repo = state.repos.iter().find(|repo| repo.id == other).unwrap();
    assert_eq!(other_repo.diff_state.diff_target, None);
}

fn repo_mut(state: &mut AppState) -> &mut RepoState {
    state.repos.iter_mut().find(|r| r.id == REPO).unwrap()
}

fn reveal_resolved(
    state: &mut AppState,
    commit: &CommitId,
    files: Vec<CommitFileChange>,
) -> Vec<Effect> {
    dispatch(
        state,
        Msg::Internal(InternalMsg::CommitRevealResolved {
            repo_id: REPO,
            reference: commit.clone(),
            result: Ok(details(commit, files)),
        }),
    )
}

#[test]
fn back_after_an_indexed_selection_restores_the_previous_commit_and_diff() {
    let mut state = available_state_with_repo();
    let hex = |byte: u8| CommitId(format!("{byte:02x}").repeat(20).into());
    let (a, b) = (hex(0xaa), hex(0xbb));
    let mut builder = gitcomet_core::history_index::HistoryIndexBuilder::new(
        gitcomet_core::services::HistorySnapshot("indexed".into()),
        gitcomet_core::domain::LogScope::AllBranches,
        20,
    )
    .unwrap();
    for byte in [0xbb_u8, 0xaa] {
        builder
            .push(&[byte; 20], std::iter::empty(), false)
            .unwrap();
    }
    let index = builder
        .finish(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    repo_mut(&mut state).history_state.indexed.displayed_index = Some(index.clone());

    showing(&mut state, &a, "src/foo.rs");
    dispatch(
        &mut state,
        Msg::IndexedHistory(crate::indexed_history::IndexedHistoryMsg::Select {
            request_id: None,
            repo_id: REPO,
            commit_id: b.clone(),
            mode: crate::msg::CommitSelectMode::Single,
            projection: gitcomet_core::history_index::HistoryProjection::new(index, Vec::new()),
        }),
    );
    details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/foo.rs")));

    test_support::global_nav_step(&mut state, REPO, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state).history_state.selected_commit.as_ref(),
        Some(&a)
    );
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));

    test_support::global_nav_step(&mut state, REPO, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state).history_state.selected_commit.as_ref(),
        Some(&a)
    );
    assert_eq!(shown(&state), None);
}

#[test]
fn a_details_reload_keeps_a_follow_waiting_for_its_first_row() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("bar.rs")]);
    details_loaded(&mut state, &b, vec![change("bar.rs")]);

    answer_first_row(&mut state, &b, Some("bar.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "bar.rs")));
}

#[test]
fn reselecting_a_commit_whose_details_are_still_shown_follows_at_once() {
    let mut state = available_state_with_repo();
    let (a, b, c) = (id("a"), id("b"), id("c"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("bar.rs")]);
    answer_first_row(&mut state, &b, None);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    open_diff(&mut state, commit_diff(&a, "src/foo.rs"));
    select(&mut state, &c);

    let effects = select(&mut state, &b);
    assert_eq!(
        pending(&state).map(|pending| pending.stage),
        Some(DiffFollowStage::AwaitingFirstRow),
        "b's details are still shown, so no load comes to settle it later"
    );
    assert!(!loads_selected_diff(&effects));
    answer_first_row(&mut state, &b, Some("bar.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "bar.rs")));
}

/// Back to a selection whose snapshot holds another commit's diff restores
/// both: the replay starts no follow that the details could later answer.
#[test]
fn back_keeps_a_diff_that_is_not_the_restored_commits() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    select(&mut state, &b);
    details_loaded(&mut state, &b, vec![change("x.rs")]);
    // A's diff, as opened from a file's history, with B still selected.
    open_diff(&mut state, commit_diff(&a, "z.rs"));
    select(&mut state, &a);
    details_loaded(&mut state, &a, vec![change("z.rs")]);

    test_support::global_nav_step(&mut state, REPO, crate::model::ViewNavDir::Back);
    assert_eq!(
        repo(&state).history_state.selected_commit.as_ref(),
        Some(&b)
    );
    assert_eq!(shown(&state), Some(&commit_diff(&a, "z.rs")));
    assert_eq!(pending(&state), None, "a replay follows nothing");
    details_loaded(&mut state, &b, vec![change("x.rs")]);
    answer_first_row(&mut state, &b, Some("x.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "z.rs")));
}

fn open_content(state: &mut AppState, commit: &CommitId, path: &str) {
    dispatch(
        state,
        Msg::OpenFileContent {
            repo_id: REPO,
            source: FileSource::Commit(commit.clone()),
            path: PathBuf::from(path),
        },
    );
    assert!(repo(state).diff_state.content_preview);
}

/// The same file opened as full content keeps its target, so only the view
/// tells a follow that the user chose something else meanwhile.
#[test]
fn a_content_view_opened_before_the_details_arrive_is_not_followed_over() {
    let mut state = available_state_with_repo();
    let (a, b, c) = (id("a"), id("b"), id("c"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    open_content(&mut state, &a, "src/foo.rs");
    let effects = details_loaded(&mut state, &b, vec![change("src/foo.rs")]);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    assert!(repo(&state).diff_state.content_preview, "still the preview");
    assert!(!loads_selected_diff(&effects));
    assert_eq!(pending(&state), None);

    // The same, for a follow already waiting on its first row.
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &c);
    details_loaded(&mut state, &c, vec![change("other.rs")]);
    assert_eq!(
        pending(&state).map(|pending| pending.stage),
        Some(DiffFollowStage::AwaitingFirstRow)
    );
    open_content(&mut state, &a, "src/foo.rs");
    answer_first_row(&mut state, &c, Some("other.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
    assert_eq!(pending(&state), None);
}

/// A follow nothing can answer any more is over: a failed details load, or
/// a selection cleared while it waited.
#[test]
fn a_follow_ends_when_its_details_fail_or_its_selection_clears() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "src/foo.rs");
    select(&mut state, &b);
    assert!(pending(&state).is_some());
    dispatch(
        &mut state,
        Msg::Internal(InternalMsg::CommitDetailsLoaded {
            repo_id: REPO,
            commit_id: b.clone(),
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("unknown revision".to_string()),
            )),
        }),
    );
    assert_eq!(pending(&state), None, "a failed load answers nothing");
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));

    select(&mut state, &a);
    select(&mut state, &b);
    assert!(pending(&state).is_some());
    dispatch(
        &mut state,
        Msg::ClearCommitSelection {
            request_id: None,
            repo_id: REPO,
            close_diff: false,
        },
    );
    assert_eq!(pending(&state), None, "no selection left to follow");
    assert_eq!(shown(&state), Some(&commit_diff(&a, "src/foo.rs")));
}

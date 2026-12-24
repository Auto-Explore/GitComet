//! Picking a commit in a folder's history: it is selected, and the first file
//! it changed inside the folder opens.
use super::*;

fn pick(state: &mut AppState, commit: &CommitId, folder: &str) -> Vec<Effect> {
    dispatch(
        state,
        Msg::ShowFolderChangesAtCommit {
            request_id: Some(7),
            repo_id: REPO,
            commit_id: commit.clone(),
            folder: folder.into(),
        },
    )
}

/// What Commit details answers: the first row it draws inside the folder.
fn answer(state: &mut AppState, row: Option<&str>) -> Vec<Effect> {
    let pending = pending(state).expect("a follow").clone();
    assert_eq!(pending.stage, DiffFollowStage::AwaitingFirstRow);
    answer_for(state, pending, row)
}

fn answer_for(state: &mut AppState, asked: PendingDiffFollow, row: Option<&str>) -> Vec<Effect> {
    dispatch(
        state,
        Msg::FollowDiffToFirstRow {
            repo_id: REPO,
            commit_id: asked.commit_id,
            diff_target_rev: asked.diff_target_rev,
            target: asked.target,
            first_row: row.map(|path| DiffFollowRow {
                path: path.into(),
                old_path: None,
            }),
        },
    )
}

fn files() -> Vec<CommitFileChange> {
    vec![change("README"), change("src/b.rs"), change("src/a.rs")]
}

fn selected(state: &AppState) -> Option<&CommitId> {
    repo(state).history_state.selected_commit.as_ref()
}

fn back(state: &mut AppState) {
    super::super::test_support::global_nav_step(state, REPO, crate::model::ViewNavDir::Back);
}

fn working_tree() -> DiffTarget {
    DiffTarget::working_tree("notes".into(), DiffArea::Unstaged)
}

fn open_content(state: &mut AppState, commit: &CommitId, path: &str) {
    dispatch(
        state,
        Msg::OpenFileContent {
            repo_id: REPO,
            source: FileSource::Commit(commit.clone()),
            path: path.into(),
        },
    );
}

#[test]
fn a_pick_opens_the_first_drawn_file_inside_the_folder() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "README");

    let effects = pick(&mut state, &b, "src");
    assert_eq!(selected(&state), Some(&b));
    assert_eq!(repo(&state).history_state.selection_ack, Some(7));
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::LoadCommitDetails { commit_id, .. } if *commit_id == b)
    ));

    let effects = details_loaded(&mut state, &b, files());
    assert!(!loads_selected_diff(&effects), "README is not followed to");
    let effects = answer(&mut state, Some("src/a.rs"));
    assert!(loads_selected_diff(&effects));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/a.rs")));
    assert_eq!(pending(&state), None);

    back(&mut state);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "README")), "one step");
    assert_eq!(selected(&state), Some(&a));
}

#[test]
fn a_pick_opens_its_file_over_whatever_was_shown() {
    let (a, b) = (id("a"), id("b"));
    type Setup = fn(&mut AppState, &CommitId);
    let setups: [(&str, Setup); 4] = [
        ("nothing", |_, _| {}),
        ("a working-tree diff", |state, _| {
            open_diff(state, working_tree())
        }),
        ("a file's content", |state, a| {
            select(state, a);
            open_content(state, a, "src/a.rs");
        }),
        ("the picked commit's content", |state, _| {
            open_content(state, &id("b"), "src/a.rs")
        }),
    ];
    for (name, setup) in setups {
        let mut state = available_state_with_repo();
        setup(&mut state, &a);
        pick(&mut state, &b, "src");
        details_loaded(&mut state, &b, files());
        answer(&mut state, Some("src/b.rs"));
        assert_eq!(shown(&state), Some(&commit_diff(&b, "src/b.rs")), "{name}");
        assert!(!repo(&state).diff_state.content_preview, "{name}");
    }
}

#[test]
fn back_undoes_a_pick_of_the_commit_already_selected() {
    let b = id("b");
    type Setup = fn(&mut AppState, &CommitId);
    let setups: [(&str, Setup); 3] = [
        ("a file outside the folder", |state, b| {
            open_diff(state, commit_diff(b, "README"))
        }),
        ("no file", |_, _| {}),
        ("a step back to a file outside", |state, b| {
            open_diff(state, commit_diff(b, "README"));
            open_diff(state, commit_diff(b, "other"));
            back(state);
        }),
    ];
    for (name, setup) in setups {
        let mut state = available_state_with_repo();
        select(&mut state, &b);
        details_loaded(&mut state, &b, files());
        setup(&mut state, &b);
        let before = shown(&state).cloned();

        assert!(!loads_selected_diff(&pick(&mut state, &b, "src")));
        let canvas = repo(&state).navigation.canvas_requests;
        answer(&mut state, Some("src/b.rs"));
        assert_eq!(
            repo(&state).navigation.canvas_requests,
            canvas,
            "{name}: the pick asked for the canvas, a late file does not"
        );
        assert_eq!(shown(&state), Some(&commit_diff(&b, "src/b.rs")), "{name}");
        back(&mut state);
        assert_eq!(shown(&state), before.as_ref(), "{name}");
        assert_eq!(selected(&state), Some(&b), "{name}");
    }
}

#[test]
fn a_second_pick_before_the_file_opens_is_still_one_step() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "README");
    pick(&mut state, &b, "src");
    pick(&mut state, &b, "src");
    details_loaded(&mut state, &b, files());
    pick(&mut state, &b, "src");
    answer(&mut state, Some("src/b.rs"));

    back(&mut state);
    assert_eq!(shown(&state), Some(&commit_diff(&a, "README")));
    assert_eq!(selected(&state), Some(&a));
}

#[test]
fn whatever_the_user_does_after_the_pick_wins() {
    let (a, b, c) = (id("a"), id("b"), id("c"));
    type Later = fn(&mut AppState);
    let laters: [(&str, Later); 4] = [
        ("another commit", |state| {
            select(state, &id("c"));
        }),
        ("another file", |state| {
            open_diff(state, commit_diff(&id("b"), "README"))
        }),
        ("the shown file's content", |state| {
            open_content(state, &id("a"), "README")
        }),
        ("a submodule's file", |state| {
            dispatch(
                state,
                Msg::OpenInlineSubmoduleDiff {
                    repo_id: REPO,
                    origin: crate::model::ForeignDiffOrigin::Submodule,
                    submodule_repo_path: "/tmp/repo/sub".into(),
                    parent_submodule_path: "sub".into(),
                    entries: std::sync::Arc::from([crate::model::InlineSubmoduleDiffEntry {
                        path: "notes".into(),
                        kind: FileStatusKind::Modified,
                        target: working_tree(),
                        section: crate::model::InlineSubmoduleDiffSection::LiveUnstaged,
                    }]),
                    selected_ix: 0,
                },
            );
        }),
    ];
    for (name, later) in laters {
        for loaded in [false, true] {
            let mut state = available_state_with_repo();
            showing(&mut state, &a, "README");
            pick(&mut state, &b, "src");
            let asked = loaded.then(|| {
                details_loaded(&mut state, &b, files());
                pending(&state).unwrap().clone()
            });
            later(&mut state);
            let wins = shown(&state).cloned();
            match asked {
                Some(asked) => answer_for(&mut state, asked, Some("src/b.rs")),
                None => details_loaded(&mut state, &b, files()),
            };
            assert!(
                pending(&state).is_none_or(|pending| pending.commit_id == c),
                "{name}, loaded: {loaded}"
            );
            assert_eq!(shown(&state), wins.as_ref(), "{name}, loaded: {loaded}");
        }
    }
}

#[test]
fn an_answer_for_another_folder_of_the_commit_is_late() {
    let mut state = available_state_with_repo();
    let b = id("b");
    pick(&mut state, &b, "docs");
    details_loaded(&mut state, &b, vec![change("docs/x"), change("src/a.rs")]);
    let docs = pending(&state).unwrap().clone();
    pick(&mut state, &b, "src");
    answer_for(&mut state, docs, Some("docs/x"));
    assert_eq!(shown(&state), None);
    answer(&mut state, Some("src/a.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/a.rs")));
}

#[test]
fn a_file_the_list_does_not_draw_still_opens() {
    let mut state = available_state_with_repo();
    let b = id("b");
    pick(&mut state, &b, "src");
    details_loaded(
        &mut state,
        &b,
        vec![change("README"), renamed("src/a", "a")],
    );
    answer(&mut state, None);
    assert_eq!(shown(&state), Some(&commit_diff(&b, "a")));
    assert_eq!(old_path(shown(&state)), Some(std::path::Path::new("src/a")));
}

#[test]
fn a_commit_without_a_file_there_is_only_selected() {
    let mut state = available_state_with_repo();
    let (a, b) = (id("a"), id("b"));
    showing(&mut state, &a, "README");
    // A shallow clone's oldest commit lists no files at all.
    pick(&mut state, &b, "src");
    details_loaded(&mut state, &b, Vec::new());
    assert_eq!(pending(&state), None);
    assert_eq!(selected(&state), Some(&b));
    assert_eq!(shown(&state), Some(&commit_diff(&a, "README")));

    let c = id("c");
    pick(&mut state, &c, "src");
    dispatch(
        &mut state,
        Msg::Internal(InternalMsg::CommitDetailsLoaded {
            repo_id: REPO,
            commit_id: c.clone(),
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("unreadable".into()),
            )),
        }),
    );
    assert_eq!(pending(&state), None);
    assert_eq!(selected(&state), Some(&c));
}

#[test]
fn the_stream_opens_at_the_folders_file() {
    use crate::model::{DiffSelectionMode, StreamScope};
    let mut state = available_state_with_repo();
    state.diff_selection_mode = DiffSelectionMode::Stream;
    let b = id("b");
    pick(&mut state, &b, "src");
    details_loaded(&mut state, &b, files());
    answer(&mut state, Some("src/b.rs"));
    assert_eq!(shown(&state), Some(&commit_diff(&b, "src/b.rs")));
    assert_eq!(
        repo(&state).diff_state.stream_scope,
        Some(StreamScope::Commit { commit_id: b })
    );
}

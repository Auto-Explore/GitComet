//! A History step rewritten in place, such as by a Ctrl-click that adds a
//! commit to the selection, stays the same visit.

use super::*;
use gitcomet_state::model::EntryFate;
use gitcomet_state::msg::CommitSelectMode;

fn toggle(repo: u64, commit: &str) -> Msg {
    Msg::SelectCommitMulti {
        request_id: None,
        repo_id: RepoId(repo),
        commit_id: CommitId(commit.into()),
        mode: CommitSelectMode::Toggle,
        clicked_index: None,
        visible_order: None,
    }
}

#[gpui::test]
fn back_from_a_view_returns_to_the_history_step_rewritten_behind_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    select_commit(&view, cx, 1, "first");
    let visit = cursor(&view, cx);
    let store = ready_store(&view, cx, 1);
    let rewritten = store.snapshot().repos[0]
        .navigation
        .history_entry()
        .unwrap();
    select_view(&view, cx, Some(REVIEWS));
    dispatch(&view, cx, toggle(1, "second"));
    assert!(
        matches!(
            store.snapshot().repos[0]
                .navigation
                .main_history
                .fate(rewritten),
            EntryFate::Replaced(_)
        ),
        "the toggle rewrites the step in place"
    );

    step(&view, cx, false);
    assert_eq!(assert_history(&view, cx, 1, Some("second")), visit);
}

#[gpui::test]
fn a_step_rewritten_in_place_before_its_publication_stays_a_step(cx: &mut gpui::TestAppContext) {
    let (view, cx) = open_window(cx, 1);
    let store = ready_store(&view, cx, 1);
    cx.update(|_, _| {
        for msg in [select(1, "first"), toggle(1, "second"), select(1, "third")] {
            store.dispatch(msg);
        }
        reduced(&store);
    });
    sync_view_snapshot(cx, &view);
    assert_eq!(
        rows(&view, cx, false).len(),
        2,
        "the one publication lists the rewritten step and the root for Back"
    );
    settle(&view, cx);
    let third = assert_history(&view, cx, 1, Some("third"));

    step(&view, cx, false);
    assert_history(&view, cx, 1, Some("second"));
    step(&view, cx, true);
    assert_eq!(assert_history(&view, cx, 1, Some("third")), third);
}

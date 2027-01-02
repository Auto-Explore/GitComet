//! Who wrote the lines of a conflict in a real repository.

use super::*;
use gitcomet_core::services::ConflictSide;

const SIDES: [ConflictSide; 2] = [ConflictSide::Ours, ConflictSide::Theirs];

#[gpui::test]
fn each_side_names_the_commits_it_brings(cx: &mut gpui::TestAppContext) {
    let dir = crate::test_support::canonical_tempdir();
    let texts = [
        "one\ntwo\nthree\n",
        "one\nours\nthree\n",
        "one\ntheirs\nthree\n",
    ];
    conflicted_merge_texts(dir.path(), false, &["a.txt"], texts);
    let (store, view, cx) = open_status_window(cx, dir.path());
    // It was on before the file is opened, which reads the sides last.
    cx.update(|_, app| view.update(app, |view, cx| view.set_annotate_enabled(true, cx)));
    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged),
    });
    cx.simulate_resize(gpui::size(px(3000.0), px(900.0)));
    super::super::shortcuts::wait_until(cx, "the blame of both sides", |cx| {
        let state = store.snapshot();
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                crate::view::test_support::push_test_state(view, Arc::clone(&state), cx);
            });
        });
        draw_and_drain_test_window(cx);
        let blame = &state.repos[0].conflict_state.blame;
        SIDES.map(|side| blame.lines(side).ready().is_some()) == [true; 2]
    });

    let state = store.snapshot();
    let blame = &state.repos[0].conflict_state.blame;
    let commits = SIDES.map(|side| {
        let lines = blame.lines(side).ready().unwrap().iter();
        lines
            .map(|line| line.summary.to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        commits,
        [["base", "ours", "base"], ["base", "theirs", "base"]]
    );
    for label in ["merge_blame_local_1", "merge_blame_remote_1"] {
        assert!(cx.debug_bounds(label).is_some(), "{label}");
    }
    let diff = &state.repos[0].diff_state;
    assert!(matches!(diff.blame, Loadable::NotLoaded));
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

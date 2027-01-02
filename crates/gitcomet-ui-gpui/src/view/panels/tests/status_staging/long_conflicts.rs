//! A long conflict in a real repository. Its merge takes a while, and is there
//! in two steps.

use super::*;
use crate::view::test_support::{drain_store_worker, redraw_from_store};

/// A long file, with two lines that every version has its own of.
fn long(one: &str, two: &str) -> String {
    let filler = "x".repeat(1_000);
    let line = |at| match at {
        10 => format!("{one}\n"),
        1_100 => format!("{two}\n"),
        _ => format!("line {at} {filler}\n"),
    };
    (0..1_200).map(line).collect()
}

#[gpui::test]
fn a_long_merge_can_be_saved_before_its_sides_are_there(cx: &mut gpui::TestAppContext) {
    let [base, ours, theirs] = ["base", "ours", "theirs"].map(|name| long(name, name));
    let texts = [&base[..], &ours, &theirs];
    let (dir, store, view, renderer, cx) = open_resolver_on(cx, |dir| {
        conflicted_merge_texts(dir, false, &["a.txt"], texts);
    });
    cx.update(|_, app| renderer.update(app, |pane, cx| pick_ours(pane, cx)));
    draw_and_drain_test_window(cx);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);

    let (kept, expected) = (long("ours", "base"), (2, vec![1], Some(1)));
    super::super::shortcuts::wait_until(cx, "the merge with its sides", |cx| {
        redraw_from_store(&view, cx);
        merge_progress(cx, &view).is_some_and(|merge| merge.result == kept)
    });
    let merge = merge_progress(cx, &view).unwrap();
    assert_eq!((merge.conflicts, merge.open, merge.selected), expected);
    let is_modified = |pane: &DiffRenderer| pane.conflict_resolved_output_is_modified();
    assert!(!cx.update(|_, app| is_modified(renderer.read(app))));
    let marked = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> theirs";
    let on_disk = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert!(on_disk == long("ours", marked));
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    drain_store_worker(&view, cx);
}

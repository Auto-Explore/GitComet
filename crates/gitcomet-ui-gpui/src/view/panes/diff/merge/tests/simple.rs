//! Resolving the conflicts that need no choice between the sides.

use super::*;
use crate::view::conflict_resolver::document::SimpleRule;
use gitcomet_core::conflict_session::AutosolveRule;

const BASE: &str = "start\nfetch(url, 3)\none\ndelay = 1\ntwo\ncall(a, b)\nend\n";
const OURS: &str = "start\nfetch(link, 3)\none\ndelay = 2\ntwo\ncall(x, b)\nend\n";
const THEIRS: &str = "start\nfetch(url, 5)\none\ndelay = 3\ntwo\ncall(a, y)\nend\n";
const MERGED: &str = "start\nfetch(link, 5)\none\ndelay = 1\ntwo\ncall(x, y)\nend\n";

fn merge_words(merging: &mut Merging) {
    merging.update(|view, cx| view.merge_simple(SimpleRule::Words, cx));
}

fn words(merging: &mut Merging) -> usize {
    merging.read(|view, _| view.simple_counts()[SimpleRule::Words as usize])
}

#[gpui::test]
fn simple_conflicts_are_merged_in_one_step(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    assert_eq!(words(&mut merging), 2);
    assert_eq!(merging.selected(), Some(0));
    merge_words(&mut merging);
    assert_eq!(merging.result(), MERGED);
    assert_eq!(words(&mut merging), 0);
    // The one that is left is next.
    assert_eq!(merging.selected(), Some(1));

    let tooltip = merging.tooltip("merge_undo_local_0");
    assert!(
        tooltip.contains("both sides changed different words"),
        "{tooltip}"
    );
    merging.click("merge_undo_local_0");
    assert_eq!(merging.result(), MERGED.replace("link, 5", "url, 3"));
    assert_eq!(words(&mut merging), 1);
    merging.click_line(0);
    merging.keys("ctrl-z ctrl-z");
    assert_eq!(merging.result(), BASE);
    assert_eq!(words(&mut merging), 2);
}

#[gpui::test]
fn a_decided_conflict_is_not_merged_again(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merging.click("merge_take_local_0");
    assert_eq!(words(&mut merging), 1);
    let decided = merging.selected();
    merge_words(&mut merging);
    assert_eq!(
        merging.result(),
        MERGED.replace("fetch(link, 5)", "fetch(link, 3)")
    );
    // The selected conflict is not among them, so it stays.
    assert_eq!(merging.selected(), decided);
}

#[gpui::test]
fn a_card_offers_to_merge_both_edits(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS).narrow();
    merging.click("merge_take_both_0");
    assert_eq!(
        merging.result(),
        BASE.replace("fetch(url, 3)", "fetch(link, 5)")
    );
    // Both changed the same word, so it is one below the other.
    merging.click("merge_take_both_1");
    assert!(
        merging
            .result()
            .contains("one\ndelay = 2\ndelay = 3\ntwo\n")
    );
}

#[gpui::test]
fn a_card_offers_to_merge_two_lists(cx: &mut TestAppContext) {
    let theirs = "text\n- old\n- yours\n";
    let mut merging = Merging::open(cx, "text\n- old\n", "text\n- old\n- mine\n", theirs);
    let rule = merging.read(|view, _| match view.both_edits(0) {
        Some(MergeAction::Write { rule, .. }) => *rule,
        _ => None,
    });
    assert_eq!(rule, Some(AutosolveRule::ListsMerged));
}

#[gpui::test]
fn another_merge_has_its_own_simple_conflicts(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, BASE, OURS, THEIRS);
    merge_words(&mut merging);
    // Starting over keeps the inputs, and what is known of them.
    let (document, result) = merge(Some(BASE), OURS, THEIRS);
    merging.update(|view, cx| view.start_over(document, result, cx));
    merging.draw();
    assert_eq!(words(&mut merging), 2);
    let (document, result) = merge(Some("a\n"), "b\n", "c\n");
    merging.update(|view, cx| view.open(prepared((document, result)), Path::new("merge.txt"), cx));
    merging.draw();
    assert_eq!(words(&mut merging), 0);
}

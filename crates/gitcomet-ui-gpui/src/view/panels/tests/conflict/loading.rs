//! What becomes of a merge when its file is read again.

use super::*;

const LOCAL: MergeSide = MergeSide::Local;
const REMOTE: MergeSide = MergeSide::Remote;

#[gpui::test]
fn an_undecided_conflict_shows_its_base_text(cx: &mut TestAppContext) {
    let mut opened = Opened::new(cx, &Conflicted::twice("a.txt"));
    let progress = opened.progress();
    assert_eq!(progress.result, "base one\nmiddle\nbase two\n");
    assert_eq!((progress.open, progress.selected), (vec![0, 1], Some(0)));
    assert!(!opened.is_modified());
}

/// The file on disk is read first, since it has the conflicts in it. They can
/// be decided right away, and the sides follow.
#[gpui::test]
fn a_decision_made_before_the_sides_are_loaded_stays(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
    let before = opened.progress();
    assert_eq!((before.conflicts, before.open.len()), (2, 2));
    assert_eq!(before.result, "middle\n", "nobody knows the base yet");

    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.load(|repo| file.load_into(repo));
    let after = opened.progress();
    assert_eq!(after.result, "local one\nmiddle\nbase two\n");
    assert_eq!((after.open, after.selected), (vec![1], Some(1)));
    assert!(opened.is_modified());
}

/// Whoever reads on meanwhile stays there, if it is the same text.
#[gpui::test]
fn the_caret_stays_when_the_sides_are_loaded(cx: &mut TestAppContext) {
    let lines = [("base", "local", "remote"), ("same", "same", "same")];
    let read = Conflicted::from_lines("a.txt", lines);
    let mut changed = read.clone();
    changed.on_disk = read.on_disk.replace("same", "somebody else");
    for (file, expected) in [
        (&read, "base\nsame\ntyped"),
        (&changed, "typedbase\nsomebody else\n"),
    ] {
        let mut opened = Opened::showing(cx, &read.path, |repo| read.load_file_into(repo));
        opened.focus_result();
        opened.keys("ctrl-end");
        opened.load(|repo| file.load_into(repo));
        opened.cx.simulate_input("typed");
        opened.draw();
        assert_eq!(opened.result(), expected);
    }
}

/// Git marks conflicts that are close together as one. That says nothing about
/// a merge that has both of them already.
#[gpui::test]
fn the_selected_conflict_stays_when_the_sides_change(cx: &mut TestAppContext) {
    let names = ["one", "two", "three"].map(|name| {
        let version = |side| format!("{side} {name}");
        [version("base"), version("local"), version("remote")]
    });
    let [one, two, three] = names
        .each_ref()
        .map(|[base, local, remote]| (&base[..], &local[..], &remote[..]));
    let same = ("same", "same", "same");
    let mut file = Conflicted::from_lines("a.txt", [one, same, two, same, three]);
    let markers = |local: &str, remote: &str| {
        format!("<<<<<<< HEAD\n{local}\n=======\n{remote}\n>>>>>>> theirs\n")
    };
    file.on_disk = [
        markers("local one\nsame\nlocal two", "remote one\nsame\nremote two"),
        "same\n".into(),
        markers("local three", "remote three"),
    ]
    .concat();
    let mut opened = Opened::new(cx, &file);
    opened.focus_result();
    opened.keys("f3");
    assert_eq!(opened.progress().selected, Some(1));
    file.base = file.base.replace("base", "older");
    opened.load(|repo| file.load_into(repo));
    let progress = opened.progress();
    assert_eq!((progress.open, progress.selected), (vec![0, 1, 2], Some(1)));
}

#[gpui::test]
fn unsaved_work_moves_along_to_other_sides(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    let mut opened = Opened::new(cx, &file);
    opened.pick(1, MergeAction::TakeOnly(REMOTE));
    opened.write("typed\n");

    file.base = file.base.replace("base", "older");
    opened.load(|repo| file.load_into(repo));
    let progress = opened.progress();
    assert_eq!(progress.result, "older one\nmiddle\nremote two\ntyped\n");
    assert_eq!(progress.open, [0]);
    assert!(opened.is_modified());
}

/// Somebody else wrote the file while a merge of it is not saved. What is on
/// screen stays, and what is on disk can wait.
#[gpui::test]
fn a_file_changed_on_disk_waits_for_unsaved_work(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    let mut opened = Opened::new(cx, &file);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    let before = opened.progress();

    file.on_disk = "somebody\nelse\n".into();
    opened.load(|repo| file.load_into(repo));
    assert_eq!(opened.progress(), before);
    assert!(opened.read(|pane, _| pane.conflict_resolver.refresh_deferred));

    // Without anything to lose it is shown as soon as the store says more.
    focus_diff_panel(opened.cx, &opened.view);
    opened.keys("ctrl-z");
    assert!(!opened.is_modified());
    opened.load(|repo| repo.conflict_state.conflict_rev += 1);
    assert_eq!(opened.progress().result, "somebody\nelse\n");
    assert!(!opened.is_modified());
}

/// The store counts its revision up for all kinds of reasons.
#[gpui::test]
fn another_read_with_the_same_texts_changes_nothing(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::new(cx, &file);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.write("typed\n");
    let before = opened.progress();
    opened.load(|repo| file.load_into(repo));
    assert_eq!(opened.progress(), before);

    // Even the steps to undo are the same ones.
    focus_diff_panel(opened.cx, &opened.view);
    opened.keys("ctrl-z ctrl-z");
    assert_eq!(opened.progress().open, [0, 1]);
    assert!(!opened.is_modified());
}

#[gpui::test]
fn unsaved_work_is_back_with_its_undo_steps_when_the_file_is_opened_again(cx: &mut TestAppContext) {
    let (file, other) = (Conflicted::twice("a.txt"), Conflicted::twice("b.txt"));
    let mut opened = Opened::new(cx, &file);
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.focus_result();
    let before = opened.progress();

    opened.load(|repo| {
        set_test_conflict_status(repo, &other.path, DiffArea::Unstaged);
        other.load_into(repo);
    });
    assert_eq!(
        opened.progress().open,
        [0, 1],
        "another file, another merge"
    );
    // The keyboard is in the merge that took its place.
    opened.cx.simulate_input("typed ");
    opened.draw();
    assert_eq!(
        opened.progress().result,
        "typed base one\nmiddle\nbase two\n"
    );

    opened.load(|repo| {
        set_test_conflict_status(repo, &file.path, DiffArea::Unstaged);
        file.load_into(repo);
    });
    assert_eq!(opened.progress(), before);
    assert!(opened.is_modified());
    opened.keys("ctrl-z");
    assert_eq!(opened.progress().open, [0, 1]);
    assert!(!opened.is_modified());
}

#[gpui::test]
fn a_file_saved_half_way_opens_where_it_was_left(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    let undecided = "<<<<<<< HEAD\nlocal one\n=======\nremote one\n>>>>>>> theirs\n";
    assert!(file.on_disk.starts_with(undecided));
    file.on_disk = file.on_disk.replace(undecided, "remote one\n");
    let mut opened = Opened::new(cx, &file);
    let progress = opened.progress();
    assert_eq!(progress.result, "remote one\nmiddle\nbase two\n");
    assert_eq!((progress.open, progress.selected), (vec![1], Some(1)));
    assert!(!opened.is_modified());
}

/// Also when the file on disk has no markers any more, because it was resolved
/// in an editor.
#[gpui::test]
fn resetting_the_markers_opens_every_conflict_and_can_be_undone(cx: &mut TestAppContext) {
    let mut file = Conflicted::twice("a.txt");
    file.on_disk = "local one\nmiddle\nby hand\n".into();
    let mut opened = Opened::new(cx, &file);
    let before = opened.progress();
    assert_eq!((before.conflicts, before.open.len()), (2, 0));

    opened.click("conflict_reset_markers");
    let reset = opened.progress();
    assert_eq!(reset.result, "base one\nmiddle\nbase two\n");
    assert_eq!((&reset.open[..], reset.selected), (&[0, 1][..], Some(0)));
    assert!(opened.is_modified());
    opened.load(|repo| file.load_into(repo));
    assert_eq!(opened.progress(), reset, "it stays reset");

    focus_diff_panel(opened.cx, &opened.view);
    opened.keys("ctrl-z");
    let undone = opened.progress();
    assert_eq!((undone.result, undone.open), (before.result, before.open));
    assert!(!opened.is_modified());
}

#[gpui::test]
fn a_file_without_conflicts_has_no_markers_to_reset(cx: &mut TestAppContext) {
    let file = Conflicted::from_lines("a.txt", [("original", "changed", "original")]);
    let opened = Opened::new(cx, &file);
    assert_eq!(
        crate::kit::test_support::hover_tooltip(opened.cx, "conflict_reset_markers").as_deref(),
        Some("There are no conflict markers to restore.")
    );
}

/// Git reports a conflict of a kind this version does not know, or none yet.
#[gpui::test]
fn a_conflict_of_an_unknown_kind_is_merged_as_text(cx: &mut TestAppContext) {
    let file = Conflicted::twice("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| {
        *repo = conflict_compare_repo_state(
            REPO,
            &std::env::temp_dir(),
            &file.path,
            &file.base,
            &file.local,
            &file.remote,
            &file.on_disk,
        );
        repo.conflict_state.conflict_file_load_mode = ConflictFileLoadMode::Full;
    });
    assert_eq!(opened.progress().open, [0, 1]);
    opened.resize(2000.0);
    assert!(
        !opened.is_shown("merge_conflicts_only"),
        "nothing here is too long"
    );
    opened.pick(0, MergeAction::TakeOnly(REMOTE));
    assert_eq!(opened.progress().result, "remote one\nmiddle\n");
    assert!(opened.cx.debug_bounds("conflict_save").is_some());
}

#[gpui::test]
fn the_first_open_conflict_of_a_long_file_is_on_screen(cx: &mut TestAppContext) {
    let file = Conflicted::long("a.txt", 400, &[(300, ("base", "local", "remote"))]);
    let mut opened = Opened::new(cx, &file);
    assert_eq!(opened.progress().selected, Some(0));
    let merge = opened.cx.debug_bounds("merge_view").unwrap();
    let button = opened.cx.debug_bounds("merge_take_local_0").unwrap();
    assert!(merge.contains(&button.center()), "{button:?} in {merge:?}");
}

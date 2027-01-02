//! Files that Git leaves without a merge. They say what Local does, although
//! nobody chose that.

use super::*;
use crate::kit::test_support::hover_tooltip;

const LOCAL: MergeSide = MergeSide::Local;

/// A file with two conflicts that says what Local does.
fn as_local(path: &str) -> Conflicted {
    let mut file = Conflicted::twice(path);
    file.on_disk = file.local.clone();
    file
}

/// What the store has after it read a file that Git does not merge by line.
fn load_without_merge(file: &Conflicted, repo: &mut RepoState) {
    file.load_into(repo);
    let session = repo.conflict_state.conflict_session.take().unwrap();
    let session = Arc::unwrap_or_clone(session).without_line_merge();
    repo.conflict_state.conflict_session = Some(session.into());
}

#[gpui::test]
fn a_file_that_git_did_not_merge_has_its_conflicts(cx: &mut TestAppContext) {
    let file = as_local("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| load_without_merge(&file, repo));
    let progress = opened.progress();
    assert_eq!(progress.result, "base one\nmiddle\nbase two\n");
    assert_eq!((progress.open, progress.selected), (vec![0, 1], Some(0)));
    assert!(!opened.is_modified());
    assert_eq!(
        hover_tooltip(opened.cx, "conflict_save_stage").as_deref(),
        Some("Resolve the 2 remaining conflicts first.")
    );
}

/// Git marks the conflicts of other files, so somebody took them out.
#[gpui::test]
fn a_merged_file_that_says_what_local_does_is_resolved(cx: &mut TestAppContext) {
    let file = as_local("a.txt");
    let progress = Opened::new(cx, &file).progress();
    assert_eq!(progress.result, file.local);
    assert_eq!((progress.conflicts, progress.open), (2, vec![]));
}

#[gpui::test]
fn a_resolution_of_a_file_that_git_did_not_merge_stays(cx: &mut TestAppContext) {
    let mut file = as_local("a.txt");
    file.on_disk = "local one\nmiddle\nremote two\n".into();
    let mut opened = Opened::showing(cx, &file.path, |repo| load_without_merge(&file, repo));
    let progress = opened.progress();
    assert_eq!(progress.result, file.on_disk);
    assert_eq!((progress.conflicts, progress.open), (2, vec![]));
}

#[gpui::test]
fn unsaved_work_on_a_file_that_git_did_not_merge_moves_along(cx: &mut TestAppContext) {
    let mut file = as_local("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| load_without_merge(&file, repo));
    opened.pick(0, MergeAction::TakeOnly(LOCAL));
    opened.pick(1, MergeAction::TakeOnly(LOCAL));
    assert_eq!(opened.progress().result, file.local);

    file.remote = file.remote.replace("remote", "newer");
    opened.load(|repo| load_without_merge(&file, repo));
    let progress = opened.progress();
    assert_eq!(progress.result, file.local);
    assert_eq!((progress.conflicts, progress.open), (2, vec![]));
    assert!(opened.is_modified());
}

/// The text of such a file alone looks like a resolved one.
#[gpui::test]
fn a_file_without_markers_waits_for_its_sides(cx: &mut TestAppContext) {
    for path in ["a.txt", "b.txt"] {
        let mut file = as_local(path);
        if path == "b.txt" {
            // Long enough to be merged on another thread.
            let more = "the same line everywhere\n".repeat(60_000);
            for text in [
                &mut file.base,
                &mut file.local,
                &mut file.remote,
                &mut file.on_disk,
            ] {
                text.push_str(&more);
            }
        }
        let mut opened = Opened::showing(cx, &file.path, |repo| file.load_file_into(repo));
        assert!(!opened.is_shown("merge_view"), "{path}");
        assert!(!opened.is_shown("conflict_save_stage"), "{path}");
        let conflict = &opened.store.snapshot().repos[0].conflict_state;
        assert_eq!(conflict.conflict_file_load_mode, ConflictFileLoadMode::Full);

        opened.load(|repo| load_without_merge(&file, repo));
        let progress = opened.progress();
        assert!(progress.result.starts_with("base one\nmiddle\nbase two\n"));
        assert_eq!((progress.open, progress.selected), (vec![0, 1], Some(0)));
    }
}

/// Nobody waits for something that does not come.
#[gpui::test]
fn a_file_without_markers_is_shown_when_there_are_no_sides(cx: &mut TestAppContext) {
    let file = as_local("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| {
        file.load_file_into(repo);
        repo.conflict_state.conflict_file_load_mode = ConflictFileLoadMode::Full;
    });
    let progress = opened.progress();
    assert_eq!((progress.result, progress.conflicts), (file.local, 0));
}

/// There is no merge to show, and the text of the file does not say so.
#[gpui::test]
fn a_side_is_chosen_of_a_file_that_nobody_can_merge(cx: &mut TestAppContext) {
    let file = as_local("a.txt");
    let mut opened = Opened::showing(cx, &file.path, |repo| {
        file.load_into(repo);
        let session = repo.conflict_state.conflict_session.take().unwrap();
        let mut session = Arc::unwrap_or_clone(session);
        session.merge_plan = None;
        repo.conflict_state.conflict_session = Some(session.without_line_merge().into());
    });
    assert!(opened.is_shown("binary_use_theirs"));
    assert!(!opened.is_shown("merge_view") && !opened.is_shown("conflict_save_stage"));

    // A resolution that somebody wrote can still be saved.
    let mut file = file;
    file.on_disk = "by hand\n".into();
    opened.load(|repo| {
        file.load_into(repo);
        let session = repo.conflict_state.conflict_session.take().unwrap();
        let mut session = Arc::unwrap_or_clone(session);
        session.merge_plan = None;
        repo.conflict_state.conflict_session = Some(session.without_line_merge().into());
    });
    assert!(!opened.is_shown("binary_use_theirs"));
    assert_eq!(opened.progress().result, "by hand\n");
}

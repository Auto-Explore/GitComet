//! A resolved and staged conflict leads to the next one.

use super::*;
use crate::view::panes::diff::input::DiffPaneInput;
use gitcomet_core::text_format::{TextEncoding, TextFormat};

/// Merge conflicts in `files`, and a change of `m.txt` that nobody merged.
fn conflicts_and_a_change(dir: &Path, files: &[&str]) {
    conflicted_merge_files(dir, false, files);
    std::fs::write(dir.join("m.txt"), "base\n").unwrap();
    git(dir, &["add", "m.txt"]);
    std::fs::write(dir.join("m.txt"), "changed\n").unwrap();
}

fn shown(repo: &RepoState) -> Option<&Path> {
    match &repo.diff_state.diff_target {
        Some(DiffTarget::WorkingTree { path, .. }) => Some(path),
        _ => None,
    }
}

/// Use Local for the conflict of `file`, and put the caret into its Result.
fn decide(
    cx: &mut gpui::VisualTestContext,
    view: &View,
    store: &AppStore,
    renderer: &Entity<DiffRenderer>,
    file: &str,
) {
    super::super::shortcuts::wait_until(cx, "the merge", |cx| {
        crate::view::test_support::redraw_from_store(view, cx);
        cx.update(|_, app| {
            let pane = renderer.read(app);
            let merge = pane.merge_view();
            pane.conflict_resolver.path.as_deref() == Some(Path::new(file))
                && merge.is_some_and(|merge| merge.read(app).document().is_some())
        })
    });
    wait_for_full_conflict(cx, view, store);
    cx.update(|window, app| {
        renderer.update(app, |pane, cx| pick_ours(pane, cx));
        let result = result_input(renderer.read(app), app);
        let caret = result.read(app).focus_handle();
        window.focus(&caret, app);
    });
}

/// Use Local for the conflict of `file`, and "Save & stage".
fn resolve(
    cx: &mut gpui::VisualTestContext,
    view: &View,
    store: &AppStore,
    renderer: &Entity<DiffRenderer>,
    file: &str,
) {
    decide(cx, view, store, renderer, file);
    click(cx, "conflict_save_stage");
    wait_for_conflict_save(cx, view);
}

fn unmerged(dir: &tempfile::TempDir) -> Vec<u8> {
    git_output(dir.path(), &["diff", "--name-only", "--diff-filter=U"])
}

/// Whether the status says that `a.txt` is staged.
fn is_staged(repo: &RepoState) -> bool {
    let unstaged = repo.status_entries_for_area(DiffArea::Unstaged);
    unstaged.is_some_and(|files| files.iter().all(|file| file.path != Path::new("a.txt")))
        && repo.local_actions_in_flight == 0
        && !repo.loads_in_flight.any_in_flight()
}

/// From the first of three to the one below it, past a file that has no
/// conflict, back up to the last one, and then to that file. The keys work for
/// what is shown then, and are not typed into it.
#[gpui::test]
fn a_staged_resolution_opens_the_next_conflict(cx: &mut gpui::TestAppContext) {
    let files = ["a.txt", "k.txt", "z.txt"];
    let (dir, store, view, renderer, cx) =
        open_resolver_on(cx, |dir| conflicts_and_a_change(dir, &files));
    store.dispatch(Msg::SelectConflictDiff {
        repo_id: REPO,
        path: "k.txt".into(),
    });
    super::super::shortcuts::bind_app_keys_and_global_diff_fallback_for_test(cx);
    for (file, next) in [("k.txt", "z.txt"), ("z.txt", "a.txt"), ("a.txt", "m.txt")] {
        decide(cx, &view, &store, &renderer, file);
        cx.simulate_keystrokes("secondary-s");
        wait_for_conflict_save(cx, &view);
        wait_for(cx, &view, &store, next, |repo| {
            shown(repo) == Some(Path::new(next))
        });
        super::super::shortcuts::wait_until(cx, "the keys", |cx| {
            crate::view::test_support::redraw_from_store(&view, cx);
            cx.update(|window, app| {
                let pane = &renderer.read(app).diff_panel_focus_handle;
                pane.is_focused(window)
            })
        });
        assert_eq!(std::fs::read(dir.path().join(file)).unwrap(), b"ours\n");
    }
    assert!(unmerged(&dir).is_empty());
}

/// As after a click on "Stage" in the last file.
#[gpui::test]
fn the_diff_closes_after_the_last_resolution(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    resolve(cx, &view, &store, &renderer, "a.txt");
    wait_for(cx, &view, &store, "no diff", |repo| {
        repo.diff_state.diff_target.is_none()
    });
    assert!(unmerged(&dir).is_empty());
}

#[gpui::test]
fn a_resolution_stays_on_screen_when_no_other_file_may_open(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) =
        open_resolver_on(cx, |dir| conflicts_and_a_change(dir, &["a.txt", "b.txt"]));
    cx.update(|_, app| {
        renderer.update(app, |pane, _| {
            pane.set_open_next_file_after_last_change(false);
        });
    });
    resolve(cx, &view, &store, &renderer, "a.txt");
    wait_for(cx, &view, &store, "the status after it", is_staged);
    draw_and_drain_test_window(cx);
    assert_eq!(shown(&store.snapshot().repos[0]), Some(Path::new("a.txt")));
    assert_eq!(unmerged(&dir), b"b.txt\n");
}

/// Somebody goes on with `a.txt` while it is saved and staged, so what they did
/// is not in Git yet. The status can say that the file is staged before the save
/// tells the pane.
fn go_on_during_the_save(
    cx: &mut gpui::TestAppContext,
    go_on: impl FnOnce(&mut DiffRenderer, &mut gpui::Context<DiffRenderer>),
    check: impl FnOnce(&DiffRenderer, &gpui::App),
) {
    let (dir, store, view, renderer, cx) =
        open_resolver_on(cx, |dir| conflicts_and_a_change(dir, &["a.txt", "b.txt"]));
    wait_for_full_conflict(cx, &view, &store);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
            pane.save_worktree_resolution(REPO, "a.txt".into(), true, cx);
            go_on(pane, cx);
        });
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let staged = loop {
        let state = store.snapshot();
        if is_staged(&state.repos[0]) {
            break state;
        }
        assert!(std::time::Instant::now() < deadline, "nothing is staged");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.apply_input(DiffPaneInput::selected(staged), cx);
            assert!(pane.conflict_save_pending());
        });
    });
    wait_for_conflict_save(cx, &view);
    draw_and_drain_test_window(cx);
    assert_eq!(shown(&store.snapshot().repos[0]), Some(Path::new("a.txt")));
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        check(pane, app);
    });
    assert_eq!(unmerged(&dir), b"b.txt\n");
}

#[gpui::test]
fn text_typed_during_the_save_stays_on_screen(cx: &mut gpui::TestAppContext) {
    go_on_during_the_save(
        cx,
        |pane, cx| type_at_end(pane, "later\n", cx),
        |pane, app| assert_eq!(result_text(pane, app), "ours\nlater\n"),
    );
}

/// All of the text is saved, but in the encoding from before.
#[gpui::test]
fn an_encoding_chosen_during_the_save_stays_on_screen(cx: &mut gpui::TestAppContext) {
    let utf_16 = TextFormat {
        encoding: TextEncoding::UTF_16LE,
        bom: true,
    };
    go_on_during_the_save(
        cx,
        |pane, cx| pane.set_save_text_format(utf_16, cx),
        |pane, app| {
            assert_eq!(result_text(pane, app), "ours\n");
            assert_eq!(pane.conflict_resolver.output_save_format, Some(utf_16));
        },
    );
}

/// Git has the file open elsewhere, so nothing is staged.
#[gpui::test]
fn a_resolution_that_was_not_staged_stays_on_screen(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) =
        open_resolver_on(cx, |dir| conflicts_and_a_change(dir, &["a.txt", "b.txt"]));
    std::fs::write(dir.path().join(".git/index.lock"), "busy").unwrap();
    let before = store.snapshot().repos[0].ops_rev;
    resolve(cx, &view, &store, &renderer, "a.txt");
    wait_for(cx, &view, &store, "the failed stage", |repo| {
        repo.ops_rev >= before + 2 && repo.local_actions_in_flight == 0
    });
    draw_and_drain_test_window(cx);
    assert_eq!(shown(&store.snapshot().repos[0]), Some(Path::new("a.txt")));
    cx.update(|_, app| assert!(renderer.read(app).next_file_advance.is_none()));
}

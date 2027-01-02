//! Exercise the real index stages and the rendered resolver buttons together.
use super::{
    REPO, clean_repository_template, click, git, git_output, open_resolver_on, restore_repository,
    wait_for,
};
use gitcomet_core::domain::DiffTarget;
use gitcomet_core::test_support::git_fixture::git_command;
use std::fs;
use std::path::Path;

const BASE: &[u8] = b"base\n";
const OURS: &[u8] = b"ours\n";
const THEIRS: &[u8] = b"theirs\n";

fn stages(dir: &Path, sides: [Option<&[u8]>; 3]) {
    stages_with_mode(dir, sides, "100644");
}

fn stages_with_mode(dir: &Path, sides: [Option<&[u8]>; 3], mode: &str) {
    restore_repository(dir, clean_repository_template());
    conflict(dir, "a.txt", sides, mode);
}

fn conflict(dir: &Path, file: &str, sides: [Option<&[u8]>; 3], mode: &str) {
    git(dir, &["update-index", "--force-remove", "--", file]);
    let mut entries = String::new();
    for (stage, contents) in (1..=3).zip(sides) {
        if let Some(contents) = contents {
            fs::write(dir.join(file), contents).unwrap();
            let hash = git_output(dir, &["hash-object", "-w", "--no-filters", file]);
            let hash = std::str::from_utf8(&hash).unwrap().trim();
            entries.push_str(&format!("{mode} {hash} {stage}\t{file}\n"));
        }
    }
    let input = dir.join(".git/test-stages");
    fs::write(&input, entries).unwrap();
    let result = git_command()
        .current_dir(dir)
        .args(["update-index", "--index-info"])
        .stdin(fs::File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    fs::write(dir.join(file), b"unresolved\n").unwrap();
}

fn sides_loaded(repo: &super::RepoState) -> bool {
    repo.conflict_state.conflict_file_load_mode == gitcomet_state::model::ConflictFileLoadMode::Full
        && matches!(
            repo.conflict_state.conflict_file,
            gitcomet_state::model::Loadable::Ready(Some(_))
        )
}

fn choose(
    cx: &mut gpui::TestAppContext,
    sides: [Option<&[u8]>; 3],
    panel: &'static str,
    button: &'static str,
    expected: Option<&[u8]>,
) {
    let (dir, store, view, _, cx) = open_resolver_on(cx, |dir| stages(dir, sides));
    cx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1000.0)));
    let state = wait_for(cx, &view, &store, "full sides", sides_loaded);
    let before = state.repos[0].ops_rev;
    super::draw_and_drain_test_window(cx);
    let frame = cx.debug_bounds(panel).expect("named resolver panel");
    let action = cx.debug_bounds(button).expect("visible resolver action");
    assert!(
        frame.contains(&action.center()),
        "{button} is outside {panel}"
    );
    click(cx, button);
    let state = wait_for(cx, &view, &store, button, |repo| {
        repo.ops_rev >= before + 2 && repo.local_actions_in_flight == 0
    });
    let feedback = &state.repos[0].feedback;
    assert!(feedback.last_error.is_none(), "{:?}", feedback.last_error);
    let path = dir.path().join("a.txt");
    if let Some(bytes) = expected {
        assert_eq!(fs::read(path).unwrap(), bytes);
    } else {
        assert!(!path.try_exists().unwrap());
        assert!(git_output(dir.path(), &["ls-files", "--unmerged", "--", "a.txt"]).is_empty());
    }
    store.dispatch(gitcomet_state::msg::Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn the_opening_summary_leaves_both_focused_file_choices_clickable(cx: &mut gpui::TestAppContext) {
    use crate::view::{GitCometViewMode, components};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};

    let (dir, store, view, renderer, cx) =
        open_resolver_on(cx, |dir| stages(dir, [Some(BASE), Some(OURS), None]));
    wait_for(cx, &view, &store, "full sides", sides_loaded);
    let exit = Arc::new(AtomicI32::new(-1));
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.merge_files = Some(super::merge_window("a.txt", &exit, cx));
            cx.notify();
        });
        view.update(app, |root, cx| {
            root.view_mode = GitCometViewMode::FocusedMergetool;
            root.push_toast(
                components::ToastKind::Success,
                "Total 1 / auto-solved 0 / unsolved 1".into(),
                cx,
            );
            cx.notify();
        });
    });
    for (width, height) in [
        (1400.0, 900.0),
        (
            crate::app::WINDOW_MIN_WIDTH_PX,
            crate::app::WINDOW_MIN_HEIGHT_PX,
        ),
    ] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
        super::draw_and_drain_test_window(cx);
        let messages = cx.debug_bounds("toast_stack").expect("visible summary");
        for button in ["keep_delete_keep", "keep_delete_delete"] {
            let action = cx.debug_bounds(button).expect("a focused file choice");
            assert!(
                !action.intersects(&messages),
                "{button} covered at {width}x{height}: {action:?} {messages:?}"
            );
        }
    }
    click(cx, "keep_delete_delete");
    super::wait_for_conflict_save(cx, &view);
    assert_eq!(exit.load(Ordering::SeqCst), 0);
    assert!(!dir.path().join("a.txt").try_exists().unwrap());
    store.dispatch(gitcomet_state::msg::Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
#[cfg(unix)]
fn a_symlink_conflict_checks_out_a_link_without_editing_its_target(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, _, cx) = open_resolver_on(cx, |dir| {
        stages_with_mode(
            dir,
            [Some(b"base"), Some(b"ours"), Some(b"theirs")],
            "120000",
        );
        fs::remove_file(dir.join("a.txt")).unwrap();
        fs::write(dir.join("ours"), b"private").unwrap();
        std::os::unix::fs::symlink("ours", dir.join("a.txt")).unwrap();
    });
    let state = wait_for(cx, &view, &store, "symlink sides", sides_loaded);
    let file = state.repos[0]
        .conflict_state
        .conflict_file
        .ready()
        .unwrap()
        .as_ref()
        .unwrap();
    assert!(file.current.is_none() && file.current_bytes.is_none());
    assert!(file.disk_version.is_err());
    let before = state.repos[0].ops_rev;
    click(cx, "binary_use_theirs");
    wait_for(cx, &view, &store, "link checkout", |repo| {
        repo.ops_rev >= before + 2 && repo.local_actions_in_flight == 0
    });
    assert_eq!(
        fs::read_link(dir.path().join("a.txt")).unwrap(),
        Path::new("theirs")
    );
    assert_eq!(fs::read(dir.path().join("ours")).unwrap(), b"private");
    assert!(git_output(dir.path(), &["ls-files", "--unmerged", "--", "a.txt"]).is_empty());
    store.dispatch(gitcomet_state::msg::Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn binary_conflict_panel_checks_out_exact_theirs_bytes(cx: &mut gpui::TestAppContext) {
    let incoming = b"\xff\0\x01";
    choose(
        cx,
        [Some(BASE), Some(b"\xf1\0"), Some(incoming)],
        "binary_conflict_resolver_panel",
        "binary_use_theirs",
        Some(incoming),
    );
}

#[gpui::test]
fn keep_delete_conflict_panel_keeps_the_surviving_side(cx: &mut gpui::TestAppContext) {
    choose(
        cx,
        [Some(BASE), None, Some(THEIRS)],
        "keep_delete_conflict_resolver_panel",
        "keep_delete_keep",
        Some(THEIRS),
    );
}

#[gpui::test]
fn keep_delete_conflict_panel_removes_the_local_file(cx: &mut gpui::TestAppContext) {
    choose(
        cx,
        [Some(BASE), Some(OURS), None],
        "keep_delete_conflict_resolver_panel",
        "keep_delete_delete",
        None,
    );
}

#[gpui::test]
fn decision_conflict_panel_restores_the_ancestor(cx: &mut gpui::TestAppContext) {
    choose(
        cx,
        [Some(BASE), None, None],
        "decision_conflict_resolver_panel",
        "decision_restore_base",
        Some(BASE),
    );
}

/// The click that chooses a whole version stages it too, so that every one of
/// them leads to the next file with conflicts.
#[gpui::test]
fn a_chosen_version_leads_to_the_next_conflict(cx: &mut gpui::TestAppContext) {
    let binary = [
        Some(b"\xff\0\x01".as_slice()),
        Some(b"\xf1\0"),
        Some(b"\xf2\0"),
    ];
    for (sides, buttons) in [
        (
            binary,
            &["binary_use_base", "binary_use_ours", "binary_use_theirs"][..],
        ),
        (
            [Some(BASE), None, Some(THEIRS)],
            &["keep_delete_keep", "keep_delete_delete"],
        ),
        (
            [Some(BASE), None, None],
            &["decision_accept_delete", "decision_restore_base"],
        ),
    ] {
        for button in buttons {
            let mut app = cx.new_app();
            let (dir, store, view, _, cx) = open_resolver_on(&mut app, |dir| {
                stages(dir, sides);
                let texts = [Some(BASE), Some(OURS), Some(THEIRS)];
                conflict(dir, "b.txt", texts, "100644");
            });
            wait_for(cx, &view, &store, "full sides", sides_loaded);
            click(cx, button);
            wait_for(cx, &view, &store, button, |repo| {
                let target = repo.diff_state.diff_target.as_ref();
                matches!(target, Some(DiffTarget::WorkingTree { path, .. }) if path == Path::new("b.txt"))
            });
            let unmerged = git_output(dir.path(), &["diff", "--name-only", "--diff-filter=U"]);
            assert_eq!(unmerged, b"b.txt\n", "{button}");
            store.dispatch(gitcomet_state::msg::Msg::CloseRepo { repo_id: REPO });
            crate::view::test_support::drain_store_worker(&view, cx);
            app.quit();
        }
    }
}

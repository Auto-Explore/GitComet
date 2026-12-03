//! Search over the diff stream, against real file content.

use super::*;
use gitcomet_core::domain::{DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus};
use gitcomet_state::model::{DiffSelectionMode, StreamScope};

/// A repository whose unstaged `a.rs` has two changed lines with "needle",
/// `b.rs` none and `c.rs` one.
fn repository_with_needles() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "t@example.com"]);
    git(root, &["config", "user.name", "T"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    for name in ["a.rs", "b.rs", "c.rs"] {
        std::fs::write(root.join(name), numbered(name, 12, None)).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    let edited = |name: &str, lines: &[(usize, &str)]| {
        let text: String = (0..12)
            .map(|n| match lines.iter().find(|(at, _)| *at == n) {
                Some((_, line)) => format!("{line}\n"),
                None => format!("{name} {n}\n"),
            })
            .collect();
        std::fs::write(root.join(name), text).unwrap();
    };
    edited("a.rs", &[(2, "first needle"), (9, "second needle")]);
    edited("b.rs", &[(5, "nothing to find")]);
    edited("c.rs", &[(4, "third needle")]);
    dir
}

fn stream_label(cx: &mut gpui::VisualTestContext, view: &gpui::Entity<GitCometView>) -> String {
    cx.update(|_, app| {
        let stream = view.read(app).main_pane.read(app).diff_stream.read(app);
        stream.search_status(app).label().to_string()
    })
}

#[gpui::test]
fn stream_search_counts_every_file_and_steps_across_them(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, cx) = open_repository_in(
        cx,
        Arc::new(gitcomet_git_gix::GixBackend),
        repository_with_needles(),
    );
    // The three files as one unstaged stream, `a.rs` selected.
    let mut state = (*store.snapshot()).clone();
    state.repos[0].status = Loadable::Ready(
        RepoStatus {
            staged: Arc::default(),
            unstaged: Arc::new(
                ["a.rs", "b.rs", "c.rs"]
                    .into_iter()
                    .map(|path| FileStatus {
                        path: path.into(),
                        kind: FileStatusKind::Modified,
                        conflict: None,
                    })
                    .collect(),
            ),
        }
        .into(),
    );
    state.repos[0].diff_state.diff_target =
        Some(DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged));
    state.repos[0].diff_state.stream_scope = Some(StreamScope::Worktree {
        area: DiffArea::Unstaged,
    });
    state.diff_selection_mode = DiffSelectionMode::Stream;
    store.replace_snapshot_for_test(Arc::new(state));
    publish(cx, &view, store.snapshot());

    // The pane's search, as Ctrl/Cmd+F opens it, with a query.
    cx.update(|window, app| {
        let main_pane = view.read(app).main_pane.clone();
        assert!(main_pane.update(app, |pane, cx| pane.open_search_for_active_view(window, cx)));
        let renderer = view.read(app).diff_renderer.clone();
        renderer.update(app, |pane, cx| {
            pane.diff_search_query = "needle".into();
            cx.notify();
        });
    });
    settle(
        cx,
        &view,
        &store,
        "the search to read all three files",
        |cx| stream_label(cx, &view) == "3 in 2 files",
    );

    // A step is asked of the pane, which hands it to the stream.
    let step = |cx: &mut gpui::VisualTestContext, forward: bool, label: &str| {
        cx.update(|_, app| {
            let renderer = view.read(app).diff_renderer.clone();
            renderer.update(app, |pane, cx| {
                if forward {
                    pane.diff_search_next_match();
                } else {
                    pane.diff_search_prev_match();
                }
                cx.notify();
            });
        });
        settle(cx, &view, &store, label, |cx| {
            stream_label(cx, &view) == label
        });
    };
    step(cx, true, "1 of 3 in 2 files");
    step(cx, true, "2 of 3 in 2 files");
    // Past `a.rs`'s last match: over `b.rs`, which has none, into `c.rs`.
    step(cx, true, "3 of 3 in 2 files");
    // Past the last match of all: around to the first.
    step(cx, true, "1 of 3 in 2 files");
    // Back from the first: around to the last, in `c.rs`.
    step(cx, false, "3 of 3 in 2 files");
    // And back across the file boundary onto `a.rs`'s last match.
    step(cx, false, "2 of 3 in 2 files");

    // `a.rs` is staged away: its matches leave the count with it.
    let mut staged = (*store.snapshot()).clone();
    let Loadable::Ready(status) = &staged.repos[0].status else {
        panic!("the repository has a status");
    };
    let status = RepoStatus::clone(status);
    staged.repos[0].status = Loadable::Ready(
        RepoStatus {
            unstaged: Arc::new(
                status
                    .unstaged
                    .iter()
                    .filter(|file| file.path != Path::new("a.rs"))
                    .cloned()
                    .collect(),
            ),
            ..status
        }
        .into(),
    );
    staged.repos[0].diff_state.diff_target = None;
    store.replace_snapshot_for_test(Arc::new(staged));
    settle(cx, &view, &store, "the count to follow the list", |cx| {
        let label = stream_label(cx, &view);
        label == "1 in 1 file" || label == "1 of 1 in 1 file"
    });
}

//! The History tab of a folder beside the commit list it selects in.
use super::*;
use crate::view::panels::ContextMenuAction;
use crate::view::panes::file_history::FileHistoryPaneView;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, FileStatusKind, HistorySubject};

const REPO: RepoId = RepoId(1);

struct FolderTab {
    base: NavigationFixture,
    pane: Entity<FileHistoryPaneView>,
}

fn change(path: &str) -> CommitFileChange {
    CommitFileChange::new(path.into(), FileStatusKind::Modified)
}

/// Opens the tab for `src` over `configure`d state; it lists the commits with
/// an even index.
fn open_folder(
    cx: &mut gpui::TestAppContext,
    configure: impl FnOnce(&mut RepoState, &[Commit]),
) -> (FolderTab, &mut gpui::VisualTestContext) {
    let (base, cx) = mount_navigation(cx, false, 8);
    edit(&base, cx, |repo| configure(repo, &base.commits));
    cx.update(|window, app| {
        base.root.update(app, |view, cx| {
            view.open_file_history(REPO, HistorySubject::Folder("src".into()), window, cx)
        })
    });
    let pane = cx.update(|_, app| {
        let sidebar = base.root.read(app).sidebar_pane.read(app);
        sidebar.file_history_pane().expect("history tab").clone()
    });
    let opening = cx.update(|_, app| pane.read(app).opening_for_test());
    wait_for_store(cx, &base.root, "the tab's request", || {
        let history = &base.store.snapshot().repos[0].history_state;
        history.file_history_subject.is_some()
    });
    let listed = base.commits.iter().step_by(2).cloned().collect();
    edit(&base, cx, |repo| {
        repo.history_state.set_file_history_for_test(
            HistorySubject::Folder("src".into()),
            opening,
            log_page(listed, None),
        );
    });
    (FolderTab { base, pane }, cx)
}

fn edit(
    base: &NavigationFixture,
    cx: &mut gpui::VisualTestContext,
    change: impl FnOnce(&mut RepoState),
) {
    let mut state = (*base.store.snapshot()).clone();
    change(&mut state.repos[0]);
    base.store.replace_snapshot_for_test(Arc::new(state));
    sync_view_with_store(cx, &base.root);
}

fn show(repo: &mut RepoState, commit: &Commit, path: &str) {
    repo.diff_state.diff_target = Some(DiffTarget::commit(commit.id.clone(), path.into()));
}

fn select(repo: &mut RepoState, commit: Option<&Commit>, files: &[&str]) {
    repo.history_state.selected_commit = commit.map(|commit| commit.id.clone());
    if let Some(commit) = commit {
        repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
            id: commit.id.clone(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            authored_at_unix: 0,
            committed_at: String::new(),
            committed_at_unix: 0,
            parent_ids: Vec::new(),
            files: files.iter().map(|path| change(path)).collect(),
        }));
    }
}

impl FolderTab {
    /// The row each list marks: the tab's, then History's.
    fn marked(&self, cx: &mut gpui::VisualTestContext) -> [Option<usize>; 2] {
        let ids = cx.update(|_, app| {
            let history = self.base.history.read(app);
            let in_history =
                match history.history_navigation_selection(history.active_repo().unwrap()) {
                    Some(HistoryPrimarySelection::Commit(id)) => Some(id),
                    _ => None,
                };
            [self.pane.read(app).selected(app), in_history]
        });
        ids.map(|id| {
            let id = id?;
            self.base.commits.iter().position(|commit| commit.id == id)
        })
    }

    /// The folder picks the tab sent, by commit index.
    fn picks(&self, cx: &mut gpui::VisualTestContext) -> Vec<usize> {
        let sent = cx.update(|_, app| self.pane.read(app).sent_for_test().to_vec());
        sent.iter()
            .filter(|msg| msg.starts_with("ShowFolderChangesAtCommit"))
            .map(|msg| {
                let named = |commit: &Commit| msg.contains(commit.id.as_ref());
                self.base.commits.iter().position(named).unwrap()
            })
            .collect()
    }

    fn click_in_history(&self, cx: &mut gpui::VisualTestContext, index: usize) {
        cx.update(|_, app| {
            self.base.history.update(app, |history, _| {
                history.select_history_commit(
                    REPO,
                    self.base.commits[index].id.clone(),
                    gitcomet_state::msg::CommitSelectMode::Single,
                    Some(index),
                )
            })
        });
    }
}

#[gpui::test]
fn opening_a_folders_history_keeps_what_was_looked_at(cx: &mut gpui::TestAppContext) {
    type Configure = fn(&mut RepoState, &[Commit]);
    let cases: [(&str, Configure, &[usize], Option<usize>); 6] = [
        (
            "a working-tree diff in the folder stays",
            |repo, _| {
                select(repo, None, &[]);
                repo.diff_state.diff_target = Some(DiffTarget::working_tree(
                    "src/a.rs".into(),
                    DiffArea::Unstaged,
                ));
            },
            &[],
            None,
        ),
        (
            "a working-tree diff elsewhere does not",
            |repo, _| {
                select(repo, None, &[]);
                repo.diff_state.diff_target =
                    Some(DiffTarget::working_tree("srcs".into(), DiffArea::Unstaged));
            },
            &[0],
            Some(0),
        ),
        (
            "the selected commit, when listed",
            |repo, commits| {
                select(repo, Some(&commits[4]), &["src/a.rs"]);
                show(repo, &commits[2], "src/a.rs");
            },
            &[4],
            Some(4),
        ),
        (
            "else the shown diff's commit",
            |repo, commits| {
                select(repo, Some(&commits[3]), &[]);
                show(repo, &commits[2], "README");
            },
            &[2],
            Some(2),
        ),
        (
            "else the newest",
            |repo, commits| {
                select(repo, Some(&commits[3]), &[]);
                show(repo, &commits[5], "src/a.rs");
            },
            &[0],
            Some(0),
        ),
        (
            "a shown file of the folder is left alone",
            |repo, commits| {
                select(repo, Some(&commits[6]), &["src/b.rs", "src/a.rs"]);
                show(repo, &commits[6], "src/a.rs");
            },
            &[],
            Some(6),
        ),
    ];
    for (name, configure, picks, marked) in cases {
        let mut cx = cx.clone();
        let (tab, cx) = open_folder(&mut cx, configure);
        assert_eq!(tab.picks(cx), picks, "{name}");
        assert_eq!(tab.marked(cx)[0], marked, "{name}");
    }
}

#[gpui::test]
fn a_pick_marks_both_lists_before_the_store_answers(cx: &mut gpui::TestAppContext) {
    let (tab, cx) = open_folder(cx, |repo, commits| {
        select(repo, Some(&commits[0]), &["src/a.rs"]);
        show(repo, &commits[0], "src/a.rs");
    });
    assert_eq!(tab.marked(cx), [Some(0), Some(0)]);
    cx.simulate_keystrokes("down");
    assert_eq!(tab.marked(cx), [Some(2), Some(2)]);
    cx.simulate_keystrokes("down up");
    assert_eq!(tab.marked(cx), [Some(2), Some(2)]);
    assert_eq!(tab.picks(cx), [2, 4, 2]);
    tab.base.assert_commit(cx, 2);
}

#[gpui::test]
fn a_click_in_history_and_a_folder_pick_end_on_the_later_one(cx: &mut gpui::TestAppContext) {
    for click_first in [true, false] {
        let mut cx = cx.clone();
        let (tab, cx) = open_folder(&mut cx, |repo, commits| {
            select(repo, Some(&commits[0]), &["src/a.rs"]);
            show(repo, &commits[0], "src/a.rs");
        });
        // A click on row 3 between two picks, or after them.
        if click_first {
            tab.click_in_history(cx, 3);
            assert_eq!(tab.marked(cx), [Some(3), Some(3)]);
            // No row is marked, so Down starts at the top: commit 0 is still
            // shown, but it is no longer the selected one.
            cx.simulate_keystrokes("down");
            assert_eq!(tab.picks(cx), [0]);
            tab.base.assert_commit(cx, 0);
            assert_eq!(tab.marked(cx), [Some(0), Some(0)]);
        } else {
            cx.simulate_keystrokes("down");
            tab.click_in_history(cx, 3);
            tab.base.assert_commit(cx, 3);
            assert_eq!(tab.marked(cx), [Some(3), Some(3)]);
        }
    }
}

#[gpui::test]
fn a_folders_tab_has_no_controls_about_one_file(cx: &mut gpui::TestAppContext) {
    let (tab, cx) = open_folder(cx, |_, _| {});
    test_support::redraw(cx);
    assert!(cx.debug_bounds("file_history_mode_file").is_none());

    let row = cx.debug_bounds("picker_prompt_item_1").unwrap().center();
    cx.simulate_mouse_down(row, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(row, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    let actions = cx.update(|_, app| {
        let root = tab.base.root.read(app);
        let kind = test_support::popover_kind(root, app).expect("the row's menu");
        let host = root.popover_host.clone();
        host.update(app, |host, cx| {
            host.context_menu_actions_for_test(&kind, cx)
        })
    });
    let reveals = |action| matches!(action, &ContextMenuAction::RevealHistoryCommit { .. });
    assert!(actions.iter().any(reveals));
    assert!(!actions.iter().any(|action| matches!(
        action,
        ContextMenuAction::OpenFileAtCommit { .. }
            | ContextMenuAction::OpenFileAtCommitParent { .. }
            | ContextMenuAction::ShowFileChangesAtCommit { .. }
            | ContextMenuAction::ApplyFileChange { .. }
    )));

    cx.update(|window, app| {
        tab.base.root.update(app, |view, cx| {
            view.open_file_history(REPO, HistorySubject::File("src".into()), window, cx)
        })
    });
    test_support::redraw(cx);
    assert!(cx.debug_bounds("file_history_mode_file").is_some());
}

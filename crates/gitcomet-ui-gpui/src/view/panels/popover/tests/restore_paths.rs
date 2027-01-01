use super::branch::wait_until;
use super::file_actions::context_menu_action_for;
use super::*;
use crate::test_support::git;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
use gitcomet_core::domain::{
    DiffTarget, FileSource, FileStatus, FileStatusKind, RepositoryMode, RestorePathsLosses,
};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::PathBuf;

const REPO: RepoId = RepoId(7461);
const LABEL: &str = "Restore to this commit";

struct Fixture {
    dir: tempfile::TempDir,
    view: gpui::Entity<GitCometView>,
    old: CommitId,
}

impl Fixture {
    /// `readme.txt` and `src/a.rs` changed since `old`; `status` is what the
    /// repository shows as unstaged.
    fn new<'a>(
        cx: &'a mut gpui::TestAppContext,
        status: &[(&str, FileStatusKind)],
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-q"]);
        append_config(
            root,
            &[("user.name", "Tester"), ("user.email", "test@example.com")],
        );
        fs::create_dir(root.join("src")).unwrap();
        for text in ["old\n", "new\n"] {
            fs::write(root.join("readme.txt"), text).unwrap();
            fs::write(root.join("src/a.rs"), text).unwrap();
            git(root, &["add", "-A"]);
            git(root, &["commit", "-qm", text.trim()]);
        }
        let old = String::from_utf8(git(root, &["rev-parse", "HEAD~1"])).unwrap();
        let old = CommitId(old.trim().into());

        let (store, events) = AppStore::new_test(Arc::new(GixBackend));
        store.disable_repo_monitors_for_test();
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut repo = opening_repo_state(REPO, root);
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(RepositoryMode::WorkingTree);
        repo.file_browser.source = FileSource::Commit(old.clone());
        repo.worktree_status = Loadable::Ready(Arc::new(
            status
                .iter()
                .map(|(path, kind)| FileStatus {
                    path: (*path).into(),
                    kind: *kind,
                    conflict: None,
                    submodule: None,
                })
                .collect(),
        ));
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, REPO), cx);
                view.store
                    .insert_repo_for_test(REPO, GixBackend.open(root).unwrap());
                view.store.barrier_for_test().recv().unwrap();
            });
        });
        cx.run_until_parked();
        (Self { dir, view, old }, cx)
    }

    fn host(&self, cx: &mut gpui::VisualTestContext) -> gpui::Entity<PopoverHost> {
        cx.update(|_, app| self.view.read(app).popover_host.clone())
    }

    fn menu(&self, cx: &mut gpui::VisualTestContext, kind: PopoverKind) -> ContextMenuModel {
        self.host(cx)
            .update(cx, |host, cx| host.context_menu_model(&kind, cx).unwrap())
    }

    fn change_file_menu(&self, path: &str) -> PopoverKind {
        PopoverKind::ChangeFileMenu {
            repo_id: REPO,
            target: DiffTarget::commit(self.old.clone(), path.into()),
            kind: FileStatusKind::Modified,
            is_submodule: false,
        }
    }

    /// Chooses "Restore to this commit"; the read behind it is still to run.
    fn choose(&self, cx: &mut gpui::VisualTestContext, paths: &[&str]) {
        let action = ContextMenuAction::RestorePaths {
            repo_id: REPO,
            commit_id: self.old.clone(),
            paths: paths.iter().map(PathBuf::from).collect(),
            follow_renames: false,
        };
        self.activate(cx, action);
    }

    fn activate(&self, cx: &mut gpui::VisualTestContext, action: ContextMenuAction) {
        let host = self.host(cx);
        cx.update(|window, app| {
            host.update(app, |host, cx| {
                host.context_menu_activate_action(action, window, cx)
            });
        });
    }

    fn open_popover(&self, cx: &mut gpui::VisualTestContext) -> Option<PopoverKind> {
        self.host(cx)
            .read_with(cx, |host, _| host.popover_kind_for_tests())
    }

    fn toasts(&self, cx: &mut gpui::VisualTestContext) -> Vec<(components::ToastKind, String)> {
        cx.update(|_, app| {
            self.view
                .read(app)
                .toast_host
                .read(app)
                .toasts_for_tests(app)
        })
    }

    /// Opens the confirmation for `paths` and returns what it asks about.
    fn ask(&self, cx: &mut gpui::VisualTestContext, paths: &[&str]) -> RestorePathsLosses {
        self.choose(cx, paths);
        cx.run_until_parked();
        match self.open_popover(cx) {
            Some(PopoverKind::RestorePathsConfirm { target, .. }) => target.agreed,
            _ => panic!("the confirmation opens"),
        }
    }

    fn press_restore(&self, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
        let button = cx
            .debug_bounds("restore_paths_go")
            .expect("the Restore button renders");
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    }

    fn wait_for_content(&self, path: &str, expected: &str) {
        wait_until("the restored file", || self.read(path) == expected);
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.dir.path().join(path)).unwrap()
    }

    fn unstaged_changes(&self) -> Vec<(PathBuf, FileStatusKind)> {
        GixBackend
            .open(self.dir.path())
            .unwrap()
            .worktree_status(&gitcomet_core::services::CancellationToken::new())
            .unwrap()
            .into_iter()
            .map(|entry| (entry.path, entry.kind))
            .collect()
    }
}

fn restore_action_paths(model: &ContextMenuModel) -> Vec<PathBuf> {
    match context_menu_action_for(model, LABEL) {
        ContextMenuAction::RestorePaths { paths, .. } => paths,
        _ => panic!("the entry opens another action"),
    }
}

#[gpui::test]
fn every_menu_of_a_file_or_folder_at_a_commit_offers_restore(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    for (kind, path) in [
        (fixture.change_file_menu("src/a.rs"), "src/a.rs"),
        (
            PopoverKind::FileHistoryCommitMenu {
                repo_id: REPO,
                commit_id: fixture.old.clone(),
                path: "src/a.rs".into(),
            },
            "src/a.rs",
        ),
        (
            PopoverKind::FileBrowserFileMenu {
                repo_id: REPO,
                path: "src/a.rs".into(),
            },
            "src/a.rs",
        ),
        (
            PopoverKind::FileBrowserFolderMenu {
                repo_id: REPO,
                path: "src".into(),
                is_expanded: false,
            },
            "src",
        ),
    ] {
        let model = fixture.menu(cx, kind);
        assert_eq!(restore_action_paths(&model), [PathBuf::from(path)]);
    }
    // The whole listing has no one row to restore.
    let root = fixture.menu(
        cx,
        PopoverKind::FileBrowserFolderMenu {
            repo_id: REPO,
            path: "".into(),
            is_expanded: true,
        },
    );
    assert!(
        !root.entry_labels().contains(&LABEL),
        "{:?}",
        root.entry_labels()
    );
}

/// A file's history goes back past its renames, so the commit may only know
/// the file under an old name. Restoring brings that back and deletes nothing.
#[gpui::test]
fn file_history_restores_the_name_a_renamed_file_had(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    let root = fixture.dir.path();
    git(root, &["mv", "readme.txt", "guide.txt"]);
    git(root, &["commit", "-qm", "rename"]);
    let menu = fixture.menu(
        cx,
        PopoverKind::FileHistoryCommitMenu {
            repo_id: REPO,
            commit_id: fixture.old.clone(),
            path: "guide.txt".into(),
        },
    );

    fixture.activate(cx, context_menu_action_for(&menu, LABEL));
    cx.run_until_parked();

    let Some(PopoverKind::RestorePathsConfirm {
        target, renamed_to, ..
    }) = fixture.open_popover(cx)
    else {
        panic!("the confirmation opens");
    };
    assert_eq!(target.paths, [PathBuf::from("readme.txt")]);
    assert_eq!(renamed_to, Some(PathBuf::from("guide.txt")));
    assert_eq!(target.agreed, RestorePathsLosses::default());
    fixture.press_restore(cx);
    wait_until("the old name", || root.join("readme.txt").exists());
    fixture.wait_for_content("readme.txt", "old\n");
    assert_eq!(fixture.read("guide.txt"), "new\n");
}

#[gpui::test]
fn file_history_distinguishes_a_recreated_file_after_a_case_only_rename(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    let root = fixture.dir.path();
    git(root, &["mv", "readme.txt", "README.txt"]);
    git(root, &["commit", "-qm", "rename"]);
    let separate = !root.join("readme.txt").exists();
    if separate {
        fs::write(root.join("readme.txt"), "mine\n").unwrap();
    }

    fixture.activate(
        cx,
        ContextMenuAction::RestorePaths {
            repo_id: REPO,
            commit_id: fixture.old.clone(),
            paths: vec!["README.txt".into()],
            follow_renames: true,
        },
    );
    cx.run_until_parked();

    let Some(PopoverKind::RestorePathsConfirm {
        target, renamed_to, ..
    }) = fixture.open_popover(cx)
    else {
        panic!("the confirmation opens");
    };
    assert_eq!(renamed_to, separate.then(|| PathBuf::from("README.txt")));
    assert_eq!(
        target.agreed.overwritten,
        if separate { target.paths } else { Vec::new() }
    );
    assert!(target.agreed.removed.is_empty());
}

/// A file the commit has under no name is one that restoring deletes.
#[gpui::test]
fn file_history_deletes_a_file_the_commit_had_deleted(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    let root = fixture.dir.path();
    git(root, &["rm", "-q", "readme.txt"]);
    git(root, &["commit", "-qm", "delete"]);
    let deletion = String::from_utf8(git(root, &["rev-parse", "HEAD"])).unwrap();
    fs::write(root.join("readme.txt"), "back\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "back"]);
    let menu = fixture.menu(
        cx,
        PopoverKind::FileHistoryCommitMenu {
            repo_id: REPO,
            commit_id: CommitId(deletion.trim().into()),
            path: "readme.txt".into(),
        },
    );

    fixture.activate(cx, context_menu_action_for(&menu, LABEL));
    cx.run_until_parked();

    assert!(matches!(
        fixture.open_popover(cx),
        Some(PopoverKind::RestorePathsConfirm { target, renamed_to: None, .. })
            if target.only_deletes()
    ));
}

#[gpui::test]
fn a_conflicted_file_cannot_be_restored(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[("readme.txt", FileStatusKind::Conflicted)]);
    for (path, enabled) in [("readme.txt", false), ("src/a.rs", true)] {
        let model = fixture.menu(cx, fixture.change_file_menu(path));
        let ix = model
            .items
            .iter()
            .position(|item| {
                matches!(item, ContextMenuItem::Entry { label, .. } if label.as_ref() == LABEL)
            })
            .expect("a restore entry");
        assert_eq!(model.is_selectable(ix), enabled, "{path}");
    }
}

#[gpui::test]
fn confirming_restores_the_folder_without_staging(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);

    assert_eq!(fixture.ask(cx, &["src"]), RestorePathsLosses::default());
    fixture.press_restore(cx);

    fixture.wait_for_content("src/a.rs", "old\n");
    assert_eq!(fixture.read("readme.txt"), "new\n");
    assert_eq!(
        fixture.unstaged_changes(),
        [(PathBuf::from("src/a.rs"), FileStatusKind::Modified)]
    );
}

/// The dialog names what confirming takes away, and confirming takes it.
#[gpui::test]
fn the_dialog_names_edits_and_removals_before_confirming(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    let root = fixture.dir.path();
    fs::write(root.join("src/added.rs"), "added\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "added"]);
    fs::write(root.join("src/a.rs"), "mine\n").unwrap();

    assert_eq!(
        fixture.ask(cx, &["src"]),
        RestorePathsLosses {
            removed: vec!["src/added.rs".into()],
            overwritten: vec!["src/a.rs".into()],
        }
    );
    fixture.press_restore(cx);

    fixture.wait_for_content("src/a.rs", "old\n");
    assert!(!root.join("src/added.rs").exists());
}

#[gpui::test]
fn files_that_already_match_are_not_asked_about(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    fs::write(fixture.dir.path().join("readme.txt"), "old\n").unwrap();

    fixture.choose(cx, &["readme.txt"]);
    cx.run_until_parked();

    assert!(fixture.open_popover(cx).is_none());
    let notice = format!("readme.txt already matches {}.", fixture.old.short());
    assert_eq!(
        fixture.toasts(cx),
        [(components::ToastKind::Success, notice)]
    );
}

/// The dialog names no repository, so it must not open over another one.
#[gpui::test]
fn switching_repositories_drops_the_question(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx, &[]);
    let other = tempfile::tempdir().unwrap();
    let other_id = RepoId(REPO.0 + 1);

    fixture.choose(cx, &["readme.txt"]);
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            let mut state = (*view.state).clone();
            let mut repo = opening_repo_state(other_id, other.path());
            repo.open = Loadable::Ready(());
            state.repos.push(repo);
            state.active_repo = Some(other_id);
            push_test_state(view, Arc::new(state), cx);
        });
    });
    cx.run_until_parked();

    assert!(fixture.open_popover(cx).is_none());
    assert_eq!(fixture.toasts(cx), []);
}

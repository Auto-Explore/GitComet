use super::branch::wait_until;
use super::file_actions::context_menu_action_for;
use super::*;
use crate::test_support::git;
use crate::view::panels::tests::{app_state_with_repo, opening_repo_state, push_test_state};
use gitcomet_core::domain::RepositoryMode;
use gitcomet_git_gix::GixBackend;
use gitcomet_ui_kit::test_support::VisualTestContext;
use std::fs;

pub(super) const REPO: RepoId = RepoId(1);

pub(super) struct Fixture {
    pub(super) dir: tempfile::TempDir,
    pub(super) view: Entity<GitCometView>,
    pub(super) ids: [CommitId; 3],
}

impl Fixture {
    pub(super) fn new(cx: &mut gpui::TestAppContext) -> (Self, &mut VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-q"]);
        git(root, &["config", "user.name", "Patch Tester"]);
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "core.autocrlf", "false"]);
        let ids = [
            ("readme.txt", "first\nold\nlast\n"),
            ("omit.txt", "middle\n"),
            ("readme.txt", "first\nnew\nlast\n"),
        ]
        .map(|(name, contents)| {
            fs::write(root.join(name), contents).unwrap();
            git(root, &["add", name]);
            git(root, &["commit", "-qm", name]);
            let id = String::from_utf8(git(root, &["rev-parse", "HEAD"])).unwrap();
            CommitId(id.trim().into())
        });
        let (store, events) = AppStore::new_test(Arc::new(GixBackend));
        store.disable_repo_monitors_for_test();
        let (view, cx) = GitCometView::open_test_window(cx, store, events);
        let mut repo = opening_repo_state(REPO, root);
        repo.open = Loadable::Ready(());
        repo.repository_mode = Some(RepositoryMode::WorkingTree);
        repo.history_state.multi_selection.commits = Arc::new(vec![ids[2].clone(), ids[0].clone()]);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                push_test_state(view, app_state_with_repo(repo, REPO), cx);
                view.store
                    .insert_repo_for_test(REPO, GixBackend.open(root).unwrap());
                view.store.barrier_for_test().recv().unwrap();
            });
        });
        cx.run_until_parked();
        (Self { dir, view, ids }, cx)
    }

    fn menu(&self, cx: &mut VisualTestContext, index: usize, file: bool) -> ContextMenuModel {
        let commit_id = self.ids[index].clone();
        let kind = if file {
            PopoverKind::FileHistoryCommitMenu {
                repo_id: REPO,
                commit_id,
                path: "readme.txt".into(),
            }
        } else {
            PopoverKind::CommitMenu {
                repo_id: REPO,
                commit_id,
                refs: CommitMenuRefs::All,
            }
        };
        cx.update(|_, app| {
            self.view
                .read(app)
                .popover_host
                .clone()
                .update(app, |host, cx| host.context_menu_model(&kind, cx).unwrap())
        })
    }

    fn activate(&self, cx: &mut VisualTestContext, index: usize, label: &str) {
        self.queue(cx, index, label);
        cx.run_until_parked();
    }

    pub(super) fn queue(&self, cx: &mut VisualTestContext, index: usize, label: &str) {
        let model = self.menu(cx, index, false);
        let action = context_menu_action_for(model.submenu("Export"), label);
        cx.update(|window, app| {
            self.view
                .read(app)
                .popover_host
                .clone()
                .update(app, |host, cx| {
                    host.context_menu_activate_action(action, window, cx);
                });
        });
    }

    pub(super) fn toasts(
        &self,
        cx: &mut VisualTestContext,
    ) -> Vec<(components::ToastKind, String)> {
        cx.update(|_, app| {
            self.view
                .read(app)
                .toast_host
                .read(app)
                .toasts_for_tests(app)
        })
    }
}

#[gpui::test]
fn patch_series_needs_the_clicked_commit_and_another_even_outside_loaded_history(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    for file in [true, false] {
        let model = fixture.menu(cx, 2, file);
        let export = model.submenu("Export");
        assert_eq!(
            export.entry_labels(),
            [
                "Patch",
                "Patch multiple commits",
                "Copy changes to clipboard"
            ]
        );
        assert!(export.is_selectable(0));
        assert!(export.is_selectable(1));
        let outside = fixture.menu(cx, 1, file);
        let export = outside.submenu("Export");
        assert!(export.is_selectable(0));
        assert!(!export.is_selectable(1));
        assert!(export.tooltip(1).unwrap().contains("two commits"));
    }
    fixture.activate(cx, 1, "Patch multiple commits");
    assert!(!cx.platform().did_prompt_for_new_path());
}

#[gpui::test]
fn export_patch_prompts_preserve_single_commit_naming_and_the_original_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    let output = tempfile::tempdir().unwrap();
    let folder = output.path();
    fixture.activate(cx, 2, "Patch");
    assert!(cx.platform().did_prompt_for_paths());
    cx.platform().simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![folder.to_owned()])
    });
    cx.run_until_parked();
    let patch = folder.join(format!("commit-{}.patch", &fixture.ids[2].as_ref()[..8]));
    wait_until("single patch export", || patch.exists());
    assert!(
        fs::read_to_string(patch)
            .unwrap()
            .starts_with(&format!("From {} ", fixture.ids[2]))
    );

    fixture.activate(cx, 2, "Patch multiple commits");
    assert!(cx.platform().did_prompt_for_new_path());
    cx.platform().simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    fixture.activate(cx, 2, "Patch multiple commits");
    cx.update(|_, app| {
        fixture.view.update(app, |view, cx| {
            let mut repo = view.state.repos[0].clone();
            repo.history_state.multi_selection = Default::default();
            crate::view::test_support::push_test_state(view, app_state_with_repo(repo, REPO), cx);
        });
    });
    let dest = folder.join("selected.patch");
    cx.platform().simulate_new_path_selection(|directory| {
        assert_eq!(directory, fixture.dir.path());
        Some(dest.clone())
    });
    cx.run_until_parked();
    wait_until("patch series export", || dest.exists());
    let series = fs::read_to_string(&dest).unwrap();
    assert!(series.starts_with(&format!("From {} ", fixture.ids[0])));
    assert!(series.contains(&format!("\nFrom {} ", fixture.ids[2])));
    assert!(!series.contains(fixture.ids[1].as_ref()));
    assert!(!series.contains("omit.txt"));
}

#[gpui::test]
fn copy_changes_uses_only_the_clicked_commit_and_keeps_the_clipboard_on_error(
    cx: &mut gpui::TestAppContext,
) {
    let (mut fixture, cx) = Fixture::new(cx);
    let copy = "Copy changes to clipboard";
    let successes = |fixture: &Fixture, cx: &mut VisualTestContext| {
        fixture
            .toasts(cx)
            .into_iter()
            .filter(|(kind, _)| *kind == components::ToastKind::Success)
            .map(|(_, message)| message)
            .collect::<Vec<_>>()
    };
    let clipboard = |cx: &mut VisualTestContext| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap()
    };
    fixture.activate(cx, 0, copy);
    assert_eq!(
        successes(&fixture, cx),
        ["Commit changes copied to clipboard"]
    );
    assert_eq!(
        clipboard(cx),
        "readme.txt\n@@ -0,0 +1,3 @@\n+first\n+old\n+last\n"
    );
    fixture.activate(cx, 2, copy);
    let expected = "readme.txt\n@@ -2 +2 @@\n-old\n+new\n";
    assert_eq!(clipboard(cx), expected);
    let previous = successes(&fixture, cx);
    fixture.ids[2] = CommitId("missing".into());
    fixture.activate(cx, 2, copy);
    assert_eq!(clipboard(cx), expected);
    assert_eq!(successes(&fixture, cx), previous);
    assert!(
        fixture
            .toasts(cx)
            .iter()
            .any(|(_, text)| text.contains("Could not copy changes"))
    );
}

#[gpui::test]
fn copying_a_merge_compares_it_with_its_first_parent(cx: &mut gpui::TestAppContext) {
    let (mut fixture, cx) = Fixture::new(cx);
    let root = fixture.dir.path();
    git(root, &["checkout", "-qb", "side", fixture.ids[1].as_ref()]);
    fs::write(root.join("side.txt"), "from side\n").unwrap();
    git(root, &["add", "side.txt"]);
    git(root, &["commit", "-qm", "side"]);
    git(root, &["checkout", "-q", "-"]);
    git(root, &["merge", "--no-ff", "-m", "merge", "side"]);
    let id = String::from_utf8(git(root, &["rev-parse", "HEAD"])).unwrap();
    fixture.ids[2] = CommitId(id.trim().into());
    fixture.activate(cx, 2, "Copy changes to clipboard");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("side.txt\n@@ -0,0 +1 @@\n+from side\n"),
    );
}

#[gpui::test]
fn the_latest_copy_request_wins_when_the_previous_one_is_still_queued(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    fixture.queue(cx, 0, "Copy changes to clipboard");
    fixture.queue(cx, 2, "Copy changes to clipboard");
    cx.run_until_parked();
    assert_eq!(
        fixture.toasts(cx),
        [(
            components::ToastKind::Success,
            "Commit changes copied to clipboard".to_owned()
        )]
    );
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("readme.txt\n@@ -2 +2 @@\n-old\n+new\n"),
    );
}

#[gpui::test]
fn the_latest_commit_copy_wins_across_windows(cx: &mut gpui::TestAppContext) {
    let mut other = cx.clone();
    let (first, left) = Fixture::new(cx);
    let (second, right) = Fixture::new(&mut other);
    first.queue(left, 0, "Copy changes to clipboard");
    second.queue(right, 2, "Copy changes to clipboard");
    right.run_until_parked();
    assert_eq!(
        right
            .read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("readme.txt\n@@ -2 +2 @@\n-old\n+new\n"),
    );
    assert!(first.toasts(left).is_empty());
    assert_eq!(
        second.toasts(right),
        [(
            components::ToastKind::Success,
            "Commit changes copied to clipboard".to_owned()
        )]
    );
}

#[gpui::test]
fn copying_the_same_text_again_still_supersedes_a_queued_commit_copy(
    cx: &mut gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    let copy = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            crate::clipboard::write_text(
                app,
                "same".into(),
                crate::clipboard::CopySource::ContextMenu,
            );
        });
    };
    copy(cx);
    fixture.queue(cx, 0, "Copy changes to clipboard");
    copy(cx);
    let revision = crate::clipboard::files_revision();
    cx.run_until_parked();
    assert_eq!(crate::clipboard::files_revision(), revision);
    assert!(fixture.toasts(cx).is_empty());
}

#[gpui::test]
fn queued_commit_copy_preserves_an_external_clipboard_write(cx: &mut gpui::TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".to_owned()));
    let revision = crate::clipboard::files_revision();
    fixture.queue(cx, 0, "Copy changes to clipboard");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("external".to_owned()));
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("external"),
    );
    assert_eq!(crate::clipboard::files_revision(), revision);
    assert!(fixture.toasts(cx).is_empty());
}

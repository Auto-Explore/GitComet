//! The shelf's menus, its Shelve dialog and the section's availability.

use super::branch::click_debug_selector;
use super::*;
use crate::test_support::{git, refresh_and_draw};
use crate::view::ShelfPopoverKind;
use crate::view::branch_sidebar::SidebarSection;
use gitcomet_core::domain::{CommitId, RepoSpec, RepoStatus, RepositoryMode};
use gitcomet_core::shelf::{PatchName, ShelfEntry, ShelfFile, ShelfFileStatus, ShelfId};
use std::fs;

const REPO: RepoId = RepoId(4712);

/// Waits on real Git, which a loaded machine running the whole suite slows.
fn wait_until(description: &str, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn entry() -> ShelfEntry {
    ShelfEntry {
        id: ShelfId::parse("shelf-1700000000-000000001").unwrap(),
        time: 1_700_000_000,
        branch: Some("main".to_owned()),
        base: CommitId("a".repeat(40).into()),
        name: "half-done parser".to_owned(),
        files: vec![ShelfFile {
            status: ShelfFileStatus::Modified,
            patch: PatchName::numbered(0),
            path: "src/parse.rs".into(),
            old_path: None,
        }],
    }
}

fn changed_status() -> RepoStatus {
    RepoStatus {
        unstaged: vec![gitcomet_core::domain::FileStatus {
            path: "a.txt".into(),
            kind: gitcomet_core::domain::FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]
        .into(),
        ..RepoStatus::default()
    }
}

/// The menu `kind` builds over a repository `edit` has set up.
fn menu_model(
    cx: &mut gpui::TestAppContext,
    edit: impl FnOnce(&mut RepoState),
    kind: PopoverKind,
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                REPO,
                RepoSpec {
                    workdir: std::env::temp_dir().join("shelf_ui_test_menus"),
                },
            );
            edit(&mut repo);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(REPO),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&kind, cx))
        })
        .unwrap_or_else(|| panic!("expected a menu for {kind:?}"))
    })
}

fn entry_reason(model: &ContextMenuModel, label: &str) -> Option<String> {
    model.items.iter().find_map(|item| match item {
        ContextMenuItem::Entry {
            label: entry_label,
            disabled_reason,
            ..
        } if entry_label.as_ref() == label => Some(
            disabled_reason
                .as_ref()
                .map(|reason| reason.to_string())
                .unwrap_or_default(),
        ),
        _ => None,
    })
}

#[gpui::test]
fn the_section_menu_says_why_shelving_cannot_run(cx: &mut gpui::TestAppContext) {
    let kind = PopoverKind::shelf(REPO, ShelfPopoverKind::SectionMenu);
    let loading = menu_model(
        cx,
        |repo| repo.status = Loadable::Ready(Arc::new(changed_status())),
        kind.clone(),
    );
    assert_eq!(
        entry_reason(&loading, "Shelve changes").as_deref(),
        Some("Wait for the repository to finish loading.")
    );

    let unborn = menu_model(
        cx,
        |repo| {
            repo.head_branch = Loadable::Ready("main".to_owned());
            repo.branches = Loadable::Ready(Arc::new(Vec::new()));
            repo.status = Loadable::Ready(Arc::new(changed_status()));
        },
        kind.clone(),
    );
    assert_eq!(
        entry_reason(&unborn, "Shelve changes").as_deref(),
        Some("Make the first commit before shelving changes.")
    );

    let clean = menu_model(
        cx,
        |repo| {
            repo.detached_head_commit = Some(CommitId("b".repeat(40).into()));
            repo.status = Loadable::Ready(Arc::new(RepoStatus::default()));
        },
        kind.clone(),
    );
    assert_eq!(
        entry_reason(&clean, "Shelve changes").as_deref(),
        Some("No changes to shelve.")
    );

    let ready = menu_model(
        cx,
        |repo| {
            repo.detached_head_commit = Some(CommitId("b".repeat(40).into()));
            repo.status = Loadable::Ready(Arc::new(changed_status()));
        },
        kind,
    );
    assert_eq!(entry_reason(&ready, "Shelve changes").as_deref(), Some(""));
    assert_eq!(entry_reason(&ready, "Refresh shelf").as_deref(), Some(""));
}

#[gpui::test]
fn an_entry_menu_names_it_and_offers_unshelve_and_delete(cx: &mut gpui::TestAppContext) {
    let entry = entry();
    let id = entry.id.clone();
    let model = menu_model(
        cx,
        move |repo| repo.shelf.entries = Loadable::Ready(Arc::new(vec![entry])),
        PopoverKind::shelf(REPO, ShelfPopoverKind::Menu { id }),
    );
    assert!(model.items.iter().any(|item| matches!(
        item,
        ContextMenuItem::Label(text) if text.as_ref() == "half-done parser"
    )));
    assert_eq!(
        model.entry_labels(),
        vec![
            "Show files",
            "Unshelve",
            "Unshelve and keep entry",
            "Delete"
        ]
    );
}

#[test]
fn a_bare_repository_has_no_shelf_section() {
    let mut repo = RepoState::new_opening(
        REPO,
        RepoSpec {
            workdir: std::env::temp_dir().join("shelf_ui_test_bare"),
        },
    );
    // The section shows once something is on the shelf.
    assert!(!SidebarSection::Shelf.is_available(Some(&repo)));
    repo.shelf.entries = Loadable::Ready(Arc::new(vec![entry()]));
    assert!(SidebarSection::Shelf.is_available(Some(&repo)));
    repo.repository_mode = Some(RepositoryMode::Bare);
    assert!(!SidebarSection::Shelf.is_available(Some(&repo)));
    assert_eq!(
        crate::view::panels::popover::shelf::shelve_unavailable(&repo),
        Some("A bare repository has no working folder.")
    );
}

#[gpui::test]
fn the_shelve_dialog_shelves_only_the_checked_files(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join("a.txt"), "a\n").unwrap();
    fs::write(root.join("b.txt"), "b\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    fs::write(root.join("a.txt"), "a\nchanged\n").unwrap();
    fs::write(root.join("b.txt"), "b\nchanged\n").unwrap();

    let (store, events) = AppStore::new_test(Arc::new(gitcomet_git_gix::GixBackend));
    store.disable_repo_monitors_for_test();
    store.dispatch(Msg::OpenRepo(root.to_owned()));
    wait_until("repository status", || {
        store.snapshot().repos.iter().any(|repo| {
            repo.status
                .ready()
                .is_some_and(|status| status.unstaged.len() == 2)
        })
    });
    let repo_id = store.snapshot().active_repo.unwrap();
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    // The branches, and so HEAD's commit, load with the sidebar.
    wait_until("HEAD's commit", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        store.snapshot().repos[0].head_commit_id().is_some()
    });
    cx.update(|window, app| {
        let _ = window.draw(app);
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.open_popover_centered(
                PopoverKind::shelf(repo_id, ShelfPopoverKind::Shelve),
                window,
                cx,
            );
            host.shelf
                .name
                .clone()
                .unwrap()
                .update(cx, |input, cx| input.set_text("just a", cx));
        });
    });
    wait_until("the dialog's file list", || {
        cx.run_until_parked();
        refresh_and_draw(cx);
        cx.debug_bounds("shelve_file_1").is_some()
    });
    // The list follows status order; uncheck b.txt.
    click_debug_selector(cx, "shelve_file_1");
    refresh_and_draw(cx);
    click_debug_selector(cx, "shelve_confirm");
    wait_until("the shelved entry", || {
        cx.run_until_parked();
        store.snapshot().repos[0]
            .shelf
            .entries
            .ready()
            .is_some_and(|entries| entries.len() == 1)
    });

    let snapshot = store.snapshot();
    let entries = snapshot.repos[0].shelf.entries.ready().unwrap();
    let entry = &entries[0];
    assert_eq!(entry.name, "just a");
    assert_eq!(
        entry
            .files
            .iter()
            .map(|file| file.path.clone())
            .collect::<Vec<_>>(),
        vec![std::path::PathBuf::from("a.txt")]
    );
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "a\n");
    assert_eq!(
        fs::read_to_string(root.join("b.txt")).unwrap(),
        "b\nchanged\n"
    );
    cx.update(|_, app| assert!(!view.read(app).popover_host.read(app).is_open()));
}

use super::*;
use gitcomet_core::domain::{CommitDetails, CommitFileChange, CommitId, FileStatusKind};
use gitcomet_state::model::{DiffFollowTarget, Loadable, RepoId};

const SHA_A: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA_B: &str = "89abcdef0123456789abcdef0123456789abcdef";

fn file(path: &str) -> CommitFileChange {
    CommitFileChange::new(std::path::PathBuf::from(path), FileStatusKind::Modified)
}

fn push_commit(
    view: &gpui::Entity<super::super::GitCometView>,
    cx: &mut gpui::VisualTestContext,
    repo_id: RepoId,
    sha: &str,
    files: Vec<CommitFileChange>,
) {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-commit-file-select"));
            repo.history_state.selected_commit = Some(CommitId(sha.into()));
            // Loading another commit's details always moves this rev.
            repo.history_state.commit_details_rev = u64::from(sha.as_bytes()[0]);
            repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
                id: CommitId(sha.into()),
                message: "subject".to_string(),
                author_name: String::new(),
                author_email: String::new(),
                authored_at_unix: 0,
                committed_at: "2026-03-08 12:34:56 +0200".to_string(),
                committed_at_unix: 0,
                parent_ids: vec![],
                files,
            }));
            push_test_state(this, app_state_with_repo(repo, repo_id), cx);
        });
    });
    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });
}

fn click_row(cx: &mut gpui::VisualTestContext, selector: String, modifiers: gpui::Modifiers) {
    let center = cx
        .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} should render"))
        .center();
    cx.simulate_mouse_move(center, None, modifiers);
    cx.simulate_mouse_down(center, gpui::MouseButton::Left, modifiers);
    cx.simulate_mouse_up(center, gpui::MouseButton::Left, modifiers);
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

/// Drawn row indices of the file rows (folder rows excluded).
fn file_rows(cx: &mut gpui::VisualTestContext, repo_id: RepoId) -> Vec<usize> {
    (0..16)
        .filter(|ix| {
            cx.debug_bounds(Box::leak(
                format!("commit_file_{}_{ix}", repo_id.0).into_boxed_str(),
            ))
            .is_some()
        })
        .collect()
}

fn selection(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    repo_id: RepoId,
) -> Vec<String> {
    cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .commit_list_selected_paths(repo_id, crate::view::rows::FileListId::CommitFiles)
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    })
}

/// In a tree, Shift-click spans the drawn file rows, stepping over folder
/// rows, and a different commit starts with no selection.
#[gpui::test]
fn commit_file_tree_shift_click_spans_drawn_files(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(162);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, _cx| {
                pane.file_list_layout = crate::view::FileListLayout::Tree;
            });
        });
    });
    push_commit(
        &view,
        cx,
        repo_id,
        SHA_A,
        vec![file("src/a.rs"), file("src/nested/b.rs"), file("web/c.rs")],
    );

    // Drawn: src/, nested/, b.rs, a.rs, web/, c.rs.
    let rows = file_rows(cx, repo_id);
    assert_eq!(rows.len(), 3, "three file rows: {rows:?}");
    assert!(
        rows[2] > rows[1] + 1,
        "a folder row sits between the last two files: {rows:?}"
    );
    let selector = |ix: usize| format!("commit_file_{}_{ix}", repo_id.0);
    let shift = gpui::Modifiers {
        shift: true,
        ..Default::default()
    };

    // `src/a.rs` to `web/c.rs` is two drawn files, though `src/nested/b.rs`
    // sorts between them.
    click_row(cx, selector(rows[1]), gpui::Modifiers::default());
    click_row(cx, selector(rows[2]), shift);
    assert_eq!(selection(cx, &view, repo_id), ["src/a.rs", "web/c.rs"]);

    click_row(cx, selector(rows[0]), shift);
    assert_eq!(
        selection(cx, &view, repo_id),
        ["src/nested/b.rs", "src/a.rs"],
        "the anchor stays on the plain-clicked row"
    );

    push_commit(&view, cx, repo_id, SHA_B, vec![file("other.rs")]);
    assert!(selection(cx, &view, repo_id).is_empty());
}

/// Submodule rows carry no file change, so the selection's apply skips them.
#[gpui::test]
fn commit_file_selection_apply_skips_submodules(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(163);
    let mut submodule = file("vendor/lib");
    submodule.is_submodule = true;
    push_commit(
        &view,
        cx,
        repo_id,
        SHA_A,
        vec![file("a.rs"), file("b.rs"), submodule],
    );
    let ctrl = gpui::Modifiers {
        control: true,
        ..Default::default()
    };
    click_row(
        cx,
        format!("commit_file_{}_0", repo_id.0),
        gpui::Modifiers::default(),
    );
    click_row(cx, format!("commit_file_{}_1", repo_id.0), ctrl);
    click_row(cx, format!("commit_file_{}_2", repo_id.0), ctrl);
    assert_eq!(selection(cx, &view, repo_id).len(), 3);

    let paths = cx.update(|_window, app| {
        view.read(app)
            .details_pane
            .read(app)
            .commit_list_paths_for_action(
                repo_id,
                crate::view::rows::FileListId::CommitFiles,
                Path::new("b.rs"),
            )
    });
    assert_eq!(
        paths,
        [
            std::path::PathBuf::from("a.rs"),
            std::path::PathBuf::from("b.rs")
        ]
    );
}

fn folder_menu_entries(
    cx: &mut gpui::VisualTestContext,
    view: &gpui::Entity<super::super::GitCometView>,
    kind: &PopoverKind,
) -> Vec<(String, ContextMenuAction)> {
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host.update(cx, |host, cx| {
                host.context_menu_model(kind, cx)
                    .expect("a context menu model")
                    .items
                    .into_iter()
                    .filter_map(|item| match item {
                        ContextMenuItem::Entry { label, action, .. } => {
                            Some((label.to_string(), *action))
                        }
                        _ => None,
                    })
                    .collect()
            })
        })
    })
}

fn commit_tree_view(
    cx: &mut gpui::TestAppContext,
    repo_id: RepoId,
) -> (
    gpui::Entity<super::super::GitCometView>,
    &mut gpui::VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, _cx| {
                pane.file_list_layout = crate::view::FileListLayout::Tree;
            });
        });
    });
    let mut added = file("src/a.rs");
    added.kind = FileStatusKind::Added;
    push_commit(
        &view,
        cx,
        repo_id,
        SHA_A,
        vec![added, file("src/nested/b.rs"), file("web/c.rs")],
    );
    (view, cx)
}

/// A commit tree's folder menu applies the folder's files, as the active
/// filter shows them.
#[gpui::test]
fn commit_folder_menu_applies_the_folders_shown_files(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(164);
    let (view, cx) = commit_tree_view(cx, repo_id);

    let folder = cx
        .debug_bounds(Box::leak(
            format!("commit_file_dir_{}_0", repo_id.0).into_boxed_str(),
        ))
        .expect("the src folder row renders")
        .center();
    cx.simulate_mouse_down(folder, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(folder, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    let kind = cx
        .update(|_window, app| {
            view.read(app)
                .popover_host
                .read(app)
                .popover_kind_for_tests()
        })
        .expect("the folder menu opens");
    assert!(
        matches!(
            &kind,
            PopoverKind::FileListFolderMenu {
                list: crate::view::rows::FileListId::CommitFiles,
                key,
                apply_source: Some(gitcomet_core::domain::ApplyChangeSource::Commit(id)),
                ..
            } if key.as_ref() == Path::new("src") && id.as_ref() == SHA_A
        ),
        "{kind:?}"
    );

    let apply = folder_menu_entries(cx, &view, &kind)
        .into_iter()
        .find(|(label, _)| label.starts_with("Apply"))
        .expect("an apply entry");
    assert_eq!(apply.0, "Apply changes (2)");
    let history = folder_menu_entries(cx, &view, &kind)
        .into_iter()
        .find(|(label, _)| label == "Folder history");
    assert!(matches!(
        history,
        Some((_, ContextMenuAction::OpenFileHistory { subject, .. }))
            if subject == gitcomet_core::domain::HistorySubject::Folder("src".into())
    ));
    let ContextMenuAction::ApplyFileChange { target, .. } = apply.1 else {
        panic!("expected the apply action");
    };
    assert_eq!(
        target.paths,
        [
            std::path::PathBuf::from("src/nested/b.rs"),
            std::path::PathBuf::from("src/a.rs")
        ],
        "the folder's files in drawn order"
    );

    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane.update(cx, |pane, _cx| {
                pane.commit_file_filter = crate::view::rows::CommitFileFilter::Added;
            });
        });
    });
    let filtered = folder_menu_entries(cx, &view, &kind)
        .into_iter()
        .find(|(label, _)| label.starts_with("Apply"))
        .expect("an apply entry");
    assert_eq!(filtered.0, "Apply change", "only the shown file is applied");
}

/// "Collapse all under here" folds the folder and every folder inside it;
/// "Expand all under here" opens them all again.
#[gpui::test]
fn folder_menu_collapses_and_expands_everything_under_it(cx: &mut gpui::TestAppContext) {
    let repo_id = RepoId(165);
    let (view, cx) = commit_tree_view(cx, repo_id);
    assert_eq!(file_rows(cx, repo_id).len(), 3);
    let set_collapsed = |cx: &mut gpui::VisualTestContext, collapsed: bool| {
        cx.update(|window, app| {
            view.update(app, |this, cx| {
                this.popover_host.update(cx, |host, cx| {
                    host.context_menu_activate_action(
                        ContextMenuAction::SetFileListFolderCollapsed {
                            repo_id,
                            list: crate::view::rows::FileListId::CommitFiles,
                            key: Arc::from(Path::new("src")),
                            chain: Arc::from(vec![Arc::from(Path::new("src"))]),
                            collapsed,
                            recursive: true,
                        },
                        window,
                        cx,
                    );
                });
            });
        });
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
    };
    let collapsed_dirs = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_window, app| {
            let mut dirs: Vec<String> = view
                .read(app)
                .details_pane
                .read(app)
                .file_list_collapsed_for(repo_id, crate::view::rows::FileListId::CommitFiles)
                .set()
                .iter()
                .map(|dir| dir.display().to_string())
                .collect();
            dirs.sort();
            dirs
        })
    };

    set_collapsed(cx, true);
    assert_eq!(collapsed_dirs(cx), ["src", "src/nested"]);
    assert_eq!(file_rows(cx, repo_id).len(), 1, "only web/c.rs is shown");

    set_collapsed(cx, false);
    assert!(collapsed_dirs(cx).is_empty());
    assert_eq!(file_rows(cx, repo_id).len(), 3);
}

/// The file menu has no "Open diff"; the row's click opens the diff, and for a
/// renamed file that diff reads its old side from the rename source.
#[gpui::test]
fn commit_file_click_opens_a_renamed_file_from_its_old_path(cx: &mut gpui::TestAppContext) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(164);
    push_commit(
        &view,
        cx,
        repo_id,
        SHA_A,
        vec![
            CommitFileChange::new(
                std::path::PathBuf::from("src/new.rs"),
                FileStatusKind::Renamed,
            )
            .with_old_path(Some(std::path::PathBuf::from("src/old.rs"))),
        ],
    );
    cx.update(|_window, app| {
        view.update(app, |this, _cx| {
            this.store
                .replace_snapshot_for_test(Arc::clone(&this.state));
        });
    });

    click_row(
        cx,
        format!("commit_file_{}_0", repo_id.0),
        gpui::Modifiers::default(),
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let target = loop {
        let target = cx.update(|_window, app| {
            view.read(app).store.snapshot().repos[0]
                .diff_state
                .diff_target
                .clone()
        });
        if let Some(target) = target {
            break target;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the row click should open the file's diff"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(target.file_path(), Some(Path::new("src/new.rs")));
    assert_eq!(target.old_file_path(), Some(Path::new("src/old.rs")));
}

/// Seeds a diff of `SHA_A:z.rs` waiting to follow `SHA_B`, whose files in
/// Git's order are `z.rs`, `src/b.rs` (added) and `a.rs`, and returns the
/// diff the store moves to.
fn first_row_follow(
    cx: &mut gpui::TestAppContext,
    layout: crate::view::FileListLayout,
    details_collapsed: bool,
) -> DiffTarget {
    first_row_follow_after(cx, layout, details_collapsed, false)
}

/// With `settled_first`, the same state is drawn once without the follow, so
/// only the follow changes when it arrives.
fn first_row_follow_after(
    cx: &mut gpui::TestAppContext,
    layout: crate::view::FileListLayout,
    details_collapsed: bool,
    settled_first: bool,
) -> DiffTarget {
    first_row_follow_filtered(
        cx,
        layout,
        details_collapsed,
        settled_first,
        crate::view::rows::CommitFileFilter::All,
    )
}

/// The same with the commit files list showing only `filter`, set on the
/// shown commit before the follow arrives. Returns the diff once the follow
/// is answered, whether or not it moved.
fn first_row_follow_filtered(
    cx: &mut gpui::TestAppContext,
    layout: crate::view::FileListLayout,
    details_collapsed: bool,
    settled_first: bool,
    filter: crate::view::rows::CommitFileFilter,
) -> DiffTarget {
    first_row_follow_to(
        cx,
        layout,
        details_collapsed,
        settled_first,
        filter,
        DiffFollowTarget::SameFile,
    )
}

/// The same for a follow that wants `target`.
fn first_row_follow_to(
    cx: &mut gpui::TestAppContext,
    layout: crate::view::FileListLayout,
    details_collapsed: bool,
    settled_first: bool,
    filter: crate::view::rows::CommitFileFilter,
    target: DiffFollowTarget,
) -> DiffTarget {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::GitCometView::open_test_window(cx, store, events);
    let repo_id = RepoId(163);
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, _cx| pane.file_list_layout = layout);
            this.set_details_collapsed(details_collapsed, cx);
        });
    });
    let shown = DiffTarget::commit(CommitId(SHA_A.into()), "z.rs".into());
    let push = |cx: &mut gpui::VisualTestContext, follow: bool| {
        cx.update(|_window, app| {
            view.update(app, |this, cx| {
                let mut repo = opening_repo_state(repo_id, Path::new("/tmp/repo-first-row-follow"));
                repo.open = Loadable::Ready(());
                let selected = CommitId(SHA_B.into());
                repo.history_state.selected_commit = Some(selected.clone());
                repo.history_state.selected_commit_rev = 1;
                repo.history_state.commit_details_rev = 1;
                repo.history_state.commit_details = Loadable::Ready(Arc::new(CommitDetails {
                    id: selected.clone(),
                    message: "subject".to_string(),
                    author_name: String::new(),
                    author_email: String::new(),
                    authored_at_unix: 0,
                    committed_at: "2026-03-08 12:34:56 +0200".to_string(),
                    committed_at_unix: 0,
                    parent_ids: vec![],
                    files: vec![
                        file("z.rs"),
                        CommitFileChange::new("src/b.rs".into(), FileStatusKind::Added),
                        file("a.rs"),
                    ],
                }));
                repo.diff_state.diff_target = Some(shown.clone());
                repo.diff_state.diff_target_rev = 7;
                repo.history_state.pending_diff_follow =
                    follow.then_some(gitcomet_state::model::PendingDiffFollow {
                        commit_id: selected,
                        diff_target_rev: 7,
                        stage: gitcomet_state::model::DiffFollowStage::AwaitingFirstRow,
                        target: target.clone(),
                    });
                push_test_state(this, app_state_with_repo(repo, repo_id), cx);
            });
        });
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
    };
    if settled_first {
        push(cx, false);
    }
    // A filter belongs to the shown commit: switching commits resets it.
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.details_pane
                .update(cx, |pane, cx| pane.set_commit_file_filter(filter, cx));
        });
    });
    push(cx, true);
    let mut followed = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        cx.update(|window, app| {
            let _ = window.draw(app);
        });
        cx.run_until_parked();
        let (target, answered) = cx.update(|_window, app| {
            let repo = &view.read(app).store.snapshot().repos[0];
            (
                repo.diff_state.diff_target.clone(),
                repo.history_state.pending_diff_follow.is_none(),
            )
        });
        if answered {
            followed = target;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    followed.expect("the details pane answers the follow and a diff stays open")
}

#[gpui::test]
fn a_follow_into_a_folder_opens_its_first_drawn_file(cx: &mut gpui::TestAppContext) {
    use crate::view::rows::CommitFileFilter;
    // `a.rs` is drawn above it, and the second filter draws nothing in `src`.
    for filter in [CommitFileFilter::All, CommitFileFilter::Modified] {
        let mut cx = cx.clone();
        let shown = first_row_follow_to(
            &mut cx,
            crate::view::FileListLayout::Flat,
            false,
            true,
            filter,
            DiffFollowTarget::InFolder {
                folder: "src".into(),
                owes_step: true,
            },
        );
        assert_eq!(
            shown,
            DiffTarget::commit(CommitId(SHA_B.into()), "src/b.rs".into())
        );
    }
}

#[gpui::test]
fn a_follow_without_the_open_file_opens_the_first_flat_row(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        first_row_follow(cx, crate::view::FileListLayout::Flat, false),
        DiffTarget::commit(CommitId(SHA_B.into()), "a.rs".into()),
        "the flat list sorts by path, unlike Git's order"
    );
}

#[gpui::test]
fn a_follow_without_the_open_file_opens_the_first_tree_row(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        first_row_follow(cx, crate::view::FileListLayout::Tree, false),
        DiffTarget::commit(CommitId(SHA_B.into()), "src/b.rs".into()),
        "folders come first in a tree"
    );
}

#[gpui::test]
fn a_follow_without_the_open_file_opens_the_first_grouped_row(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        first_row_follow(cx, crate::view::FileListLayout::Groups, false),
        DiffTarget::commit(CommitId(SHA_B.into()), "src/b.rs".into()),
        "the Added group comes before Modified"
    );
}

#[gpui::test]
fn a_follow_without_the_open_file_answers_with_the_details_pane_collapsed(
    cx: &mut gpui::TestAppContext,
) {
    assert_eq!(
        first_row_follow(cx, crate::view::FileListLayout::Flat, true),
        DiffTarget::commit(CommitId(SHA_B.into()), "a.rs".into()),
    );
}

#[gpui::test]
fn a_follow_without_the_open_file_opens_the_first_row_the_filter_shows(
    cx: &mut gpui::TestAppContext,
) {
    assert_eq!(
        first_row_follow_filtered(
            cx,
            crate::view::FileListLayout::Flat,
            false,
            true,
            crate::view::rows::CommitFileFilter::Added,
        ),
        DiffTarget::commit(CommitId(SHA_B.into()), "src/b.rs".into()),
        "a.rs sorts first but the Added filter hides it"
    );
}

#[gpui::test]
fn a_follow_keeps_the_diff_when_the_filter_hides_every_row(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        first_row_follow_filtered(
            cx,
            crate::view::FileListLayout::Flat,
            false,
            true,
            crate::view::rows::CommitFileFilter::Renamed,
        ),
        DiffTarget::commit(CommitId(SHA_A.into()), "z.rs".into()),
        "no drawn row: the diff stays and the follow is dropped"
    );
}

#[gpui::test]
fn a_follow_arriving_alone_still_reaches_the_details_pane(cx: &mut gpui::TestAppContext) {
    assert_eq!(
        first_row_follow_after(cx, crate::view::FileListLayout::Flat, false, true),
        DiffTarget::commit(CommitId(SHA_B.into()), "a.rs".into()),
        "a pending follow is part of the pane's fingerprint"
    );
}

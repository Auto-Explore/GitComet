use super::*;
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileSource};
use gitcomet_core::services::GitBackend;
use std::path::PathBuf;

mod conflict_blame;
mod conflict_panels;
mod fixture;
mod line_keys;
mod long_conflicts;
mod marker_handoff;
mod next_file_advance;
mod resolved_conflicts;
mod save_receipts;
use fixture::{clean_repository_template, restore_repository};

const REPO: RepoId = RepoId(791);
type View = Entity<GitCometView>;

#[derive(Clone, Copy, Debug)]
enum Surface {
    All,
    Row,
    RowUnrelatedSelection,
    Selected,
    UntrackedAll,
    TrackedAll,
    Confirmation,
    ContextMenu,
    CommandPalette,
    Folder,
    Shortcut(&'static str),
    PaletteRename,
    DiscardSelected,
    DiscardPath,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Failure {
    None,
    IndexLocked,
    GitUnavailable,
}

#[derive(Clone, Copy, Debug)]
enum Viewed {
    Diff(DiffArea),
    Content,
    Editor,
}

fn git(dir: &Path, args: &[&str]) {
    crate::test_support::git(dir, args);
}

fn git_output(dir: &Path, args: &[&str]) -> Vec<u8> {
    crate::test_support::git(dir, args)
}

fn commit(dir: &Path, message: &str) {
    git(
        dir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qam",
            message,
        ],
    );
}

struct ScenarioApp {
    app: gpui::TestAppContext,
    store: Option<AppStore>,
    finished: bool,
}

impl ScenarioApp {
    fn finish(&mut self) -> std::result::Result<(), std::sync::mpsc::RecvTimeoutError> {
        if self.finished {
            return Ok(());
        }
        self.app.quit();
        let result = self
            .store
            .as_ref()
            .map(|store| {
                store
                    .shutdown_for_test()
                    .recv_timeout(std::time::Duration::from_secs(30))
            })
            .unwrap_or(Ok(()));
        self.finished = true;
        result
    }
}

impl Drop for ScenarioApp {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            eprintln!("staging scenario teardown: {error}");
        }
    }
}

fn open_status_window<'a>(
    cx: &'a mut gpui::TestAppContext,
    root: &Path,
) -> (AppStore, View, &'a mut gpui::VisualTestContext) {
    let backend = gitcomet_git_gix::GixBackend.open(root).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, root);
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    // These scenarios drive conflict reloads explicitly, including reads
    // that finish between a save and the next UI snapshot.
    store.disable_repo_monitors_for_test();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    (store, view, cx)
}

fn wait_for(
    cx: &mut gpui::VisualTestContext,
    view: &View,
    store: &AppStore,
    description: &str,
    ready: impl Fn(&RepoState) -> bool,
) -> Arc<AppState> {
    crate::view::test_support::drain_store_worker(view, cx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let snapshot = store.snapshot();
        let is_ready = ready(&snapshot.repos[0]);
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                crate::view::test_support::push_test_state(this, Arc::clone(&snapshot), cx)
            });
        });
        cx.run_until_parked();
        if is_ready {
            return snapshot;
        }
        let latest = store.snapshot();
        if ready(&latest.repos[0]) {
            cx.update(|_, app| {
                view.update(app, |this, cx| {
                    crate::view::test_support::push_test_state(this, Arc::clone(&latest), cx);
                });
            });
            draw_and_drain_test_window(cx);
            return latest;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out: {description}; target={:?}, preview={}, edit={}, git={:?}",
            snapshot.repos[0].diff_state.diff_target,
            snapshot.repos[0].diff_state.content_preview,
            snapshot.repos[0].diff_state.edit_mode,
            snapshot.git_runtime
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn click(cx: &mut gpui::VisualTestContext, selector: &str) {
    let selector = Box::leak(selector.to_string().into_boxed_str());
    // The first frame with a file's content has no change map yet. The next one
    // does, and that moves the buttons.
    draw_and_drain_test_window(cx);
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    cx.simulate_click(bounds.center(), Modifiers::default());
    draw_and_drain_test_window(cx);
}

fn content_loaded(repo: &RepoState) -> bool {
    matches!(repo.diff_state.diff, Loadable::Ready(_))
        || matches!(repo.diff_state.diff_file, Loadable::Ready(_))
        || matches!(repo.diff_state.diff_preview_text_file, Loadable::Ready(_))
}

fn wait_for_displayed_content(cx: &mut gpui::VisualTestContext, view: &View) {
    super::shortcuts::wait_until(cx, "displayed file content", |cx| {
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                crate::view::test_support::sync_store_snapshot(this, cx);
            });
        });
        cx.update(|_, app| {
            let pane = view.read(app).diff_renderer.read(app);
            let Some(repo) = pane.active_repo() else {
                return false;
            };
            if repo.diff_state.edit_mode {
                !pane.file_editor_loading() && pane.file_editor_key().is_some()
            } else {
                // Untracked files and content views read directly from disk in
                // the pane; their store diff loadables deliberately stay empty.
                content_loaded(repo) || matches!(pane.worktree_preview, Loadable::Ready(_))
            }
        })
    });
}

/// Waits for the open editor to show `disk_text`, then prepends an unsaved line.
fn type_unsaved_line(cx: &mut gpui::VisualTestContext, view: &View, disk_text: &str) {
    let diff_renderer = cx.update(|_, app| view.read(app).diff_renderer.clone());
    cx.update(|_, app| diff_renderer.update(app, |pane, cx| pane.ensure_file_editor_loaded(cx)));
    cx.run_until_parked();
    super::shortcuts::wait_until(cx, "editor loaded before typing", |cx| {
        cx.update(|_, app| {
            let pane = diff_renderer.read(app);
            !pane.file_editor_loading() && pane.file_editor_input.read(app).text() == disk_text
        })
    });
    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pane.file_editor_input.update(cx, |input, cx| {
                input.replace_utf8_range(0..0, "unsaved\n", cx);
            });
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        assert!(
            diff_renderer.read(app).file_editor_is_dirty(),
            "the edit must be dirty before pressing anything"
        );
    });
}

/// Real index mutations and their reloads must both finish before checking the
/// view. A missing repository handle would only test the dispatch's first half.
fn exercise(
    cx: &mut gpui::TestAppContext,
    area: DiffArea,
    surface: Surface,
    viewed: Viewed,
    path: &str,
    closes: bool,
) {
    exercise_with_failure(cx, area, surface, viewed, path, closes, Failure::None);
}

fn exercise_with_failure(
    cx: &mut gpui::TestAppContext,
    area: DiffArea,
    surface: Surface,
    viewed: Viewed,
    path: &str,
    closes: bool,
    failure: Failure,
) {
    let dir = tempfile::tempdir().unwrap();
    // Unwind cleanup closes the app before the directory declared above it.
    let mut scenario = ScenarioApp {
        app: cx.new_app(),
        store: None,
        finished: false,
    };
    let cx = &mut scenario.app;
    restore_repository(dir.path(), clean_repository_template());
    let tracked = ["a.txt", "b.txt", "nested/c.txt", "nested/d.txt"];
    for path in tracked {
        std::fs::write(dir.path().join(path), "base\nstaged\n").unwrap();
    }
    git(dir.path(), &["add", "."]);
    for path in tracked {
        std::fs::write(dir.path().join(path), "base\nstaged\nunstaged\n").unwrap();
    }
    std::fs::write(dir.path().join("new.txt"), "new\n").unwrap();
    if matches!(surface, Surface::PaletteRename) {
        git(dir.path(), &["mv", "moved.txt", "renamed.txt"]);
    }
    if matches!(surface, Surface::Confirmation) {
        std::fs::write(
            dir.path().join("a.txt"),
            "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n",
        )
        .unwrap();
    }
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let mut status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    if matches!(surface, Surface::PaletteRename) {
        // The status list shows only the destination, so unstaging its entries
        // one by one would leave the source's staged deletion behind.
        let staged: Vec<_> = status
            .staged
            .iter()
            .filter(|entry| {
                entry.path.ends_with("moved.txt") || entry.path.ends_with("renamed.txt")
            })
            .map(|entry| (entry.path.clone(), entry.kind))
            .collect();
        assert_eq!(
            staged,
            [(
                PathBuf::from("renamed.txt"),
                gitcomet_core::domain::FileStatusKind::Renamed
            )]
        );
    }
    if matches!(surface, Surface::Confirmation) {
        Arc::make_mut(&mut status.unstaged)[0].conflict =
            Some(gitcomet_core::domain::FileConflictKind::BothModified);
    }
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    scenario.store = Some(store.clone());
    store.disable_repo_monitors_for_test();
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    // Finish constructor settings before attaching the fixture. Tests pull
    // store snapshots explicitly because the live UI poller is disabled.
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.update(|_, app| {
        view.read(app).diff_renderer.clone().update(app, |pane, _| {
            pane.auto_save_file_edits = false;
            // These cases pin which diffs an action closes; opening the next
            // file after one is `next_file_advance`'s.
            pane.set_open_next_file_after_last_change(false);
        });
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.set_file_list_layout(
                if matches!(surface, Surface::Folder) {
                    crate::view::FileListLayout::Tree
                } else {
                    crate::view::FileListLayout::Flat
                },
                cx,
            );
            if matches!(surface, Surface::UntrackedAll | Surface::TrackedAll) {
                pane.set_change_tracking_view(ChangeTrackingView::SplitUntracked, cx);
            }
        });
    });
    let target = DiffTarget::working_tree(
        path.into(),
        match viewed {
            Viewed::Diff(area) => area,
            _ => DiffArea::Unstaged,
        },
    );
    store.dispatch(match viewed {
        Viewed::Diff(_) => Msg::SelectDiff {
            repo_id: REPO,
            target: target.clone(),
        },
        Viewed::Content => Msg::OpenFileContent {
            repo_id: REPO,
            source: FileSource::WorkingDirectory,
            path: path.into(),
        },
        Viewed::Editor => Msg::OpenFileEditor {
            repo_id: REPO,
            path: path.into(),
        },
    });
    let description = format!("selected file target: {surface:?} {area:?} {viewed:?} {path}");
    wait_for(cx, &view, &store, &description, |repo| {
        repo.diff_state.diff_target.as_ref() == Some(&target)
            && match viewed {
                Viewed::Diff(_) => !repo.diff_state.content_preview,
                _ => repo.diff_state.content_preview,
            }
    });
    wait_for_displayed_content(cx, &view);
    if matches!(viewed, Viewed::Editor) {
        type_unsaved_line(cx, &view, "base\nstaged\nunstaged\n");
    }
    if matches!(
        surface,
        Surface::Selected
            | Surface::Shortcut(_)
            | Surface::RowUnrelatedSelection
            | Surface::DiscardSelected
    ) {
        cx.update(|_, app| {
            view.read(app).details_pane.clone().update(app, |pane, cx| {
                let mut selection = StatusMultiSelection::default();
                match area {
                    DiffArea::Unstaged => {
                        selection.explicit_section = Some(StatusSection::CombinedUnstaged);
                        selection.unstaged = vec!["a.txt".into(), "new.txt".into()];
                    }
                    DiffArea::Staged => {
                        selection.explicit_section = Some(StatusSection::Staged);
                        selection.staged = vec!["a.txt".into(), "nested/c.txt".into()];
                    }
                }
                if matches!(surface, Surface::RowUnrelatedSelection) {
                    match area {
                        DiffArea::Unstaged => {
                            selection.unstaged = vec!["b.txt".into(), "nested/c.txt".into()]
                        }
                        DiffArea::Staged => {
                            selection.staged = vec!["b.txt".into(), "nested/c.txt".into()]
                        }
                    }
                }
                pane.status_multi_selection.insert(REPO, selection);
                cx.notify();
            });
        });
    }
    let index_before = git_output(dir.path(), &["ls-files", "--stage"]);
    if failure == Failure::IndexLocked {
        std::fs::write(dir.path().join(".git/index.lock"), "locked by test").unwrap();
    } else if failure == Failure::GitUnavailable {
        store.dispatch(Msg::SetGitRuntimeState(
            gitcomet_core::process::GitRuntimeState {
                preference: gitcomet_core::process::GitExecutablePreference::Custom(PathBuf::new()),
                availability: gitcomet_core::process::GitExecutableAvailability::Unavailable {
                    detail: "unavailable in test".into(),
                },
            },
        ));
        crate::view::test_support::drain_store_worker(&view, cx);
    }
    draw_and_drain_test_window(cx);
    let snapshot = store.snapshot();
    let before = snapshot.repos[0].ops_rev;
    let status_rev = match area {
        DiffArea::Unstaged => snapshot.repos[0].worktree_status_rev,
        DiffArea::Staged => snapshot.repos[0].staged_status_rev,
    };
    let selector = match surface {
        Surface::All | Surface::Confirmation => match area {
            DiffArea::Unstaged => "stage_all_button".to_string(),
            DiffArea::Staged => "unstage_all_button".to_string(),
        },
        Surface::Selected => match area {
            DiffArea::Unstaged => "stage_selected_button".to_string(),
            DiffArea::Staged => "unstage_selected_button".to_string(),
        },
        Surface::UntrackedAll => "stage_all_untracked_button".to_string(),
        Surface::TrackedAll => "stage_all_split_unstaged_button".to_string(),
        Surface::ContextMenu
        | Surface::CommandPalette
        | Surface::PaletteRename
        | Surface::Shortcut(_)
        | Surface::DiscardSelected
        | Surface::DiscardPath => String::new(),
        Surface::Folder => {
            let section = if area == DiffArea::Unstaged {
                "unstaged"
            } else {
                "staged"
            };
            let (ix, bounds) = (0..10)
                .find_map(|ix| {
                    let row = format!("status_dir_{}_{section}_{ix}", REPO.0);
                    cx.debug_bounds(Box::leak(row.into_boxed_str()))
                        .map(|bounds| (ix, bounds))
                })
                .expect("folder row");
            cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
            draw_and_drain_test_window(cx);
            format!("status_dir_action_{}_{section}_{ix}", REPO.0)
        }
        Surface::Row | Surface::RowUnrelatedSelection => {
            let section = match area {
                DiffArea::Unstaged => "unstaged",
                DiffArea::Staged => "staged",
            };
            let row = format!("status_row_{}_{section}_0", REPO.0);
            let bounds = cx.debug_bounds(Box::leak(row.into_boxed_str())).unwrap();
            cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
            draw_and_drain_test_window(cx);
            format!("status_stage_button_{}_{section}_0", REPO.0)
        }
    };
    match surface {
        Surface::ContextMenu => cx.update(|window, app| {
            view.read(app).popover_host.clone().update(app, |host, cx| {
                let action = match area {
                    DiffArea::Unstaged => ContextMenuAction::StageSelectionOrPath {
                        repo_id: REPO,
                        area,
                        path: "a.txt".into(),
                    },
                    DiffArea::Staged => ContextMenuAction::UnstageSelectionOrPath {
                        repo_id: REPO,
                        area,
                        path: "a.txt".into(),
                    },
                };
                host.context_menu_activate_action(action, window, cx);
            });
        }),
        Surface::CommandPalette | Surface::PaletteRename => cx.update(|window, app| {
            view.update(app, |this, cx| {
                let command = match area {
                    DiffArea::Unstaged => "stage-all",
                    DiffArea::Staged => "unstage-all",
                };
                this.execute_command(command, Some(window), cx);
            });
        }),
        Surface::Shortcut(key) => {
            cx.update(|window, app| {
                app.clear_key_bindings();
                crate::app::bind_app_keys_for_test(app);
                crate::app::install_global_diff_shortcut_fallback_for_test(app);
                view.read(app)
                    .diff_renderer
                    .read(app)
                    .diff_panel_focus_handle
                    .clone()
                    .focus(window, app);
            });
            cx.simulate_keystrokes(key);
            draw_and_drain_test_window(cx);
        }
        Surface::DiscardSelected | Surface::DiscardPath => {
            cx.update(|window, app| {
                view.read(app).popover_host.clone().update(app, |host, cx| {
                    host.context_menu_activate_action(
                        ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                            repo_id: REPO,
                            area,
                            path: "a.txt".into(),
                        },
                        window,
                        cx,
                    );
                });
            });
            draw_and_drain_test_window(cx);
            click(cx, "discard_changes_go");
        }
        _ => click(cx, &selector),
    }
    if matches!(surface, Surface::Confirmation) {
        assert!(
            cx.update(|_, app| crate::view::test_support::popover_is_open(view.read(app), app))
        );
        click(cx, "stage_conflict_markers_cancel_hint");
        crate::view::test_support::drain_store_worker(&view, cx);
        assert_eq!(store.snapshot().repos[0].ops_rev, before);
        assert_eq!(
            store.snapshot().repos[0].diff_state.diff_target,
            Some(target.clone())
        );
        click(cx, &selector);
        click(cx, "stage_conflict_markers_go");
    }
    wait_for(
        cx,
        &view,
        &store,
        "status action completion and refresh",
        |repo| {
            repo.ops_rev >= before + 2
                && repo.local_actions_in_flight == 0
                && if failure != Failure::None {
                    repo.feedback.last_error.is_some()
                } else {
                    (match area {
                        DiffArea::Unstaged => repo.worktree_status_rev > status_rev,
                        DiffArea::Staged => repo.staged_status_rev > status_rev,
                    }) && matches!(repo.worktree_status, Loadable::Ready(_))
                        && matches!(repo.staged_status, Loadable::Ready(_))
                }
        },
    );
    // Checked before the content wait so a wrong diff fails by name.
    assert_eq!(
        store.snapshot().repos[0].diff_state.diff_target,
        (!closes).then(|| target.clone()),
        "{surface:?} {area:?} {viewed:?} {path}"
    );
    // Unavailable Git can also reject a reload. The failure cases assert that
    // the selected view survives; successful actions additionally reload it.
    if !closes && failure == Failure::None {
        wait_for_displayed_content(cx, &view);
    }
    let snapshot = store.snapshot();
    let repo = &snapshot.repos[0];
    if failure != Failure::None {
        assert!(
            repo.feedback.last_error.is_some(),
            "the action must report the expected failure: {failure:?}"
        );
        assert_eq!(
            git_output(dir.path(), &["ls-files", "--stage"]),
            index_before,
            "a rejected action must leave the index unchanged"
        );
    }
    assert!(
        failure != Failure::None || repo.feedback.last_error.is_none(),
        "{:?}",
        repo.feedback.last_error
    );
    assert_eq!(
        repo.diff_state.diff_target,
        (!closes).then_some(target),
        "{surface:?} {area:?} {viewed:?} {path}"
    );
    let acted_paths: &[&str] = match surface {
        Surface::UntrackedAll => &["new.txt"],
        Surface::Folder => &["nested/c.txt", "nested/d.txt"],
        // Every selected file moves, not just the one whose diff is shown.
        Surface::Selected | Surface::Shortcut(_) => match area {
            DiffArea::Unstaged => &["a.txt", "new.txt"],
            DiffArea::Staged => &["a.txt", "nested/c.txt"],
        },
        _ => &["a.txt"],
    };
    if failure == Failure::None {
        for acted_path in acted_paths {
            assert!(
                !repo
                    .status_entries_for_area(area)
                    .unwrap()
                    .iter()
                    .any(|entry| entry.path == Path::new(acted_path)),
                "{surface:?} {area:?}: {acted_path} must have left the list"
            );
        }
    }
    if matches!(surface, Surface::PaletteRename) {
        assert!(
            repo.staged_status_entries().unwrap().is_empty(),
            "unstage all must also unstage the old rename path"
        );
    }
    if matches!(surface, Surface::RowUnrelatedSelection) {
        cx.update(|_, app| {
            let pane = view.read(app).details_pane.read(app);
            assert_eq!(
                pane.status_multi_selection
                    .get(&REPO)
                    .unwrap()
                    .selected_paths_for_area(area),
                &[PathBuf::from("b.txt"), PathBuf::from("nested/c.txt")]
            );
        });
    }
    if !closes {
        assert_eq!(
            repo.diff_state.content_preview,
            !matches!(viewed, Viewed::Diff(_))
        );
        assert_eq!(repo.diff_state.edit_mode, matches!(viewed, Viewed::Editor));
        if matches!(viewed, Viewed::Editor) {
            cx.update(|_, app| {
                let pane = view.read(app).diff_renderer.read(app);
                assert!(pane.is_file_editor_active());
                assert!(pane.file_editor_is_dirty());
                assert!(
                    pane.file_editor_input
                        .read(app)
                        .text()
                        .starts_with("unsaved\n")
                );
            });
        }
    }
    // Release this case's windows before removing its temporary directory.
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(store.snapshot().repos.is_empty());
    drop(view);
    scenario.finish().expect("staging scenario teardown");
}

#[gpui::test]
fn stream_headings_stage_and_unstage_only_their_own_file(cx: &mut gpui::TestAppContext) {
    use gitcomet_state::model::{DiffSelectionMode, StreamScope};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    restore_repository(root, clean_repository_template());
    let original = std::fs::read_to_string(root.join("moved.txt")).unwrap();
    std::fs::write(root.join("a.txt"), "staged\n").unwrap();
    std::fs::write(root.join("moved.txt"), format!("staged\n{original}")).unwrap();
    git(root, &["add", "."]);
    std::fs::write(root.join("a.txt"), "unstaged\n").unwrap();
    let edited = format!("first\n{original}{}", "last\n".repeat(80));
    std::fs::write(root.join("moved.txt"), &edited).unwrap();

    let (store, view, cx) = open_status_window(cx, root);
    store.dispatch(gitcomet_state::diff_session::DiffStreamMsg::SetMode {
        mode: DiffSelectionMode::Stream,
    });
    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged),
    });
    wait_for(cx, &view, &store, "unstaged stream", |repo| {
        repo.diff_state.stream_scope
            == Some(StreamScope::Worktree {
                area: DiffArea::Unstaged,
            })
    });
    cx.update(|_, app| {
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.status_multi_selection.insert(
                REPO,
                StatusMultiSelection {
                    unstaged: vec!["a.txt".into(), "moved.txt".into()],
                    ..Default::default()
                },
            );
            cx.notify();
        });
    });
    draw_and_drain_test_window(cx);
    assert_eq!(
        diff_bar_stage_label(cx, &view).as_deref(),
        Some("Stage (2)")
    );
    click(cx, "diff_stream_section_stage_1");
    wait_for(cx, &view, &store, "one file left unstaged", |repo| {
        repo.worktree_status_entries()
            .is_some_and(|files| files.len() == 1)
    });
    assert_eq!(git_output(root, &["show", ":moved.txt"]), edited.as_bytes());
    assert_eq!(git_output(root, &["show", ":a.txt"]), b"staged\n");
    assert!(cx.debug_bounds("diff_stream").is_some());

    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: DiffTarget::working_tree("moved.txt".into(), DiffArea::Staged),
    });
    super::shortcuts::wait_until(cx, "the second file's pinned heading", |cx| {
        super::shortcuts::sync_store_snapshot(cx, &view);
        cx.debug_bounds("diff_stream_pinned_heading").is_some()
    });
    click(cx, "diff_stream_pinned_unstage_1");
    wait_for(cx, &view, &store, "one file left staged", |repo| {
        repo.staged_status_entries()
            .is_some_and(|files| files.len() == 1)
    });
    assert_eq!(
        git_output(root, &["show", ":moved.txt"]),
        original.as_bytes()
    );
    assert_eq!(git_output(root, &["show", ":a.txt"]), b"staged\n");
    assert_eq!(
        std::fs::read_to_string(root.join("moved.txt")).unwrap(),
        edited
    );
    assert!(cx.debug_bounds("diff_stream").is_some());
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn staging_buttons_keep_the_opposite_diff_open(cx: &mut gpui::TestAppContext) {
    for surface in [Surface::All, Surface::Row, Surface::Selected] {
        exercise(
            cx,
            DiffArea::Unstaged,
            surface,
            Viewed::Diff(DiffArea::Staged),
            "a.txt",
            false,
        );
        exercise(
            cx,
            DiffArea::Staged,
            surface,
            Viewed::Diff(DiffArea::Unstaged),
            "a.txt",
            false,
        );
    }
}

#[gpui::test]
fn staging_buttons_close_only_the_affected_diff(cx: &mut gpui::TestAppContext) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        for surface in [Surface::All, Surface::Row, Surface::Selected] {
            exercise(cx, area, surface, Viewed::Diff(area), "a.txt", true);
        }
        for surface in [Surface::Row, Surface::Selected] {
            exercise(cx, area, surface, Viewed::Diff(area), "b.txt", false);
        }
    }
}

#[gpui::test]
fn staging_buttons_preserve_content_and_unsaved_editors(cx: &mut gpui::TestAppContext) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        for surface in [Surface::All, Surface::Row] {
            for viewed in [Viewed::Content, Viewed::Editor] {
                exercise(cx, area, surface, viewed, "a.txt", false);
            }
        }
    }
}

#[gpui::test]
fn staging_split_sections_only_close_included_diffs(cx: &mut gpui::TestAppContext) {
    exercise(
        cx,
        DiffArea::Unstaged,
        Surface::UntrackedAll,
        Viewed::Diff(DiffArea::Unstaged),
        "a.txt",
        false,
    );
    exercise(
        cx,
        DiffArea::Unstaged,
        Surface::TrackedAll,
        Viewed::Diff(DiffArea::Unstaged),
        "new.txt",
        false,
    );
    exercise(
        cx,
        DiffArea::Unstaged,
        Surface::TrackedAll,
        Viewed::Diff(DiffArea::Unstaged),
        "a.txt",
        true,
    );
}

#[gpui::test]
fn staging_confirmation_preserves_opposite_diff_and_content(cx: &mut gpui::TestAppContext) {
    for viewed in [Viewed::Diff(DiffArea::Staged), Viewed::Content] {
        exercise(
            cx,
            DiffArea::Unstaged,
            Surface::Confirmation,
            viewed,
            "a.txt",
            false,
        );
    }
    exercise(
        cx,
        DiffArea::Unstaged,
        Surface::Confirmation,
        Viewed::Diff(DiffArea::Unstaged),
        "a.txt",
        true,
    );
}

#[gpui::test]
fn staging_menus_preserve_opposite_diffs_and_file_content(cx: &mut gpui::TestAppContext) {
    for surface in [Surface::ContextMenu, Surface::CommandPalette] {
        for (area, opposite) in [
            (DiffArea::Unstaged, DiffArea::Staged),
            (DiffArea::Staged, DiffArea::Unstaged),
        ] {
            exercise(cx, area, surface, Viewed::Diff(opposite), "a.txt", false);
            exercise(cx, area, surface, Viewed::Content, "a.txt", false);
        }
    }
}

#[gpui::test]
fn failed_staging_preserves_the_diff(cx: &mut gpui::TestAppContext) {
    for failure in [Failure::IndexLocked, Failure::GitUnavailable] {
        for area in [DiffArea::Unstaged, DiffArea::Staged] {
            for surface in [Surface::All, Surface::Folder, Surface::CommandPalette] {
                let path = if matches!(surface, Surface::Folder) {
                    "nested/c.txt"
                } else {
                    "a.txt"
                };
                exercise_with_failure(cx, area, surface, Viewed::Diff(area), path, false, failure);
            }
        }
    }
}

#[gpui::test]
fn palette_unstage_all_includes_both_sides_of_a_rename(cx: &mut gpui::TestAppContext) {
    exercise(
        cx,
        DiffArea::Staged,
        Surface::PaletteRename,
        Viewed::Diff(DiffArea::Staged),
        "renamed.txt",
        true,
    );
}

#[gpui::test]
fn staging_folders_and_palette_close_only_affected_diffs(cx: &mut gpui::TestAppContext) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        let opposite = if area == DiffArea::Unstaged {
            DiffArea::Staged
        } else {
            DiffArea::Unstaged
        };
        exercise(
            cx,
            area,
            Surface::Folder,
            Viewed::Diff(area),
            "nested/c.txt",
            true,
        );
        exercise(
            cx,
            area,
            Surface::Folder,
            Viewed::Diff(area),
            "a.txt",
            false,
        );
        exercise(
            cx,
            area,
            Surface::Folder,
            Viewed::Diff(opposite),
            "nested/c.txt",
            false,
        );
        exercise(
            cx,
            area,
            Surface::CommandPalette,
            Viewed::Diff(area),
            "a.txt",
            true,
        );
    }
}

#[gpui::test]
fn staging_shortcuts_consume_the_selected_paths(cx: &mut gpui::TestAppContext) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        for key in [
            "space",
            if area == DiffArea::Unstaged {
                "ctrl-s"
            } else {
                "ctrl-u"
            },
        ] {
            exercise(
                cx,
                area,
                Surface::Shortcut(key),
                Viewed::Diff(area),
                "a.txt",
                true,
            );
        }
    }
}

/// Exercise the real mouse-to-keyboard route and wait for Git's status refresh
/// between presses. Focusing the diff manually would bypass the section handler.
#[gpui::test]
fn status_section_space_after_mouse_selection_advances_and_keeps_list_focus(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::FileListLayout;
    use crate::view::rows::CommitFileSort;

    for section in [
        StatusSection::CombinedUnstaged,
        StatusSection::Unstaged,
        StatusSection::Untracked,
        StatusSection::Staged,
    ] {
        for (layout, sort, order) in [
            (
                FileListLayout::Flat,
                CommitFileSort::PathAscending,
                [0, 1, 2],
            ),
            (
                FileListLayout::Flat,
                CommitFileSort::PathDescending,
                [2, 1, 0],
            ),
            (
                FileListLayout::Tree,
                CommitFileSort::PathAscending,
                [2, 0, 1],
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut scenario = ScenarioApp {
                app: cx.new_app(),
                store: None,
                finished: false,
            };
            restore_repository(dir.path(), clean_repository_template());
            let paths = if section == StatusSection::Untracked {
                ["new/a.txt", "new/b.txt", "new/nested/c.txt"]
            } else {
                ["a.txt", "b.txt", "nested/c.txt"]
            };
            for path in paths {
                let path = dir.path().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "changed\n").unwrap();
            }
            if section == StatusSection::Staged {
                git(dir.path(), &["add", "."]);
            }
            // Leave a file in another section when the split section empties.
            if section == StatusSection::Untracked {
                std::fs::write(dir.path().join("a.txt"), "unrelated\n").unwrap();
            } else if section == StatusSection::Unstaged {
                std::fs::write(dir.path().join("other.txt"), "untracked\n").unwrap();
            }

            let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
            let status = backend
                .status(&gitcomet_core::services::CancellationToken::new())
                .unwrap();
            let mut repo = opening_repo_state(REPO, dir.path());
            repo.open = Loadable::Ready(());
            repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
            repo.worktree_status = Loadable::Ready(status.unstaged.clone());
            repo.staged_status = Loadable::Ready(status.staged.clone());
            repo.status = Loadable::Ready(Arc::new(status));
            let (store, events) = AppStore::new_test(Arc::new(TestBackend));
            scenario.store = Some(store.clone());
            store.disable_repo_monitors_for_test();
            let store_for_view = store.clone();
            let (view, cx) = scenario.app.add_window_view(|window, cx| {
                GitCometView::new(store_for_view, events, None, window, cx)
            });
            crate::view::test_support::drain_store_worker(&view, cx);
            super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
            store.insert_repo_for_test(REPO, backend);
            cx.simulate_resize(gpui::size(px(1600.0), px(1400.0)));
            cx.update(|_, app| {
                view.update(app, |root, cx| {
                    root.set_change_tracking_view(
                        if section == StatusSection::CombinedUnstaged {
                            ChangeTrackingView::Combined
                        } else {
                            ChangeTrackingView::SplitUntracked
                        },
                        cx,
                    );
                    root.details_pane.update(cx, |pane, cx| {
                        pane.set_file_list_layout(layout, cx);
                        pane.set_status_file_sort(section, sort, cx);
                    });
                });
            });
            cx.update(|_, app| {
                app.clear_key_bindings();
                crate::app::bind_app_keys_for_test(app);
                crate::app::install_global_diff_shortcut_fallback_for_test(app);
            });
            draw_and_drain_test_window(cx);
            let row = cx.update(|_, app| {
                view.read(app).details_pane.clone().update(app, |pane, cx| {
                    assert_eq!(
                        pane.status_display_order_paths(REPO, section),
                        order.map(|ix| PathBuf::from(paths[ix])),
                        "{section:?} {layout:?} {sort:?}"
                    );
                    pane.reveal_status_row(section, 1, cx).unwrap()
                })
            });
            draw_and_drain_test_window(cx);
            let selector = format!("status_row_{}_{}_{row}", REPO.0, section.id_label());
            let bounds = cx
                .debug_bounds(Box::leak(selector.into_boxed_str()))
                .unwrap();
            cx.simulate_click(
                point(bounds.left() + px(40.0), bounds.center().y),
                Modifiers::default(),
            );
            let area = section.diff_area();
            let sequence = [paths[order[1]], paths[order[2]], paths[order[0]]];
            wait_for(cx, &view, &store, "mouse-selected file", |repo| {
                repo.diff_state.diff_target
                    == Some(DiffTarget::working_tree(sequence[0].into(), area))
            });

            // Middle -> next -> previous -> empty, without further mouse clicks.
            for (ix, path) in sequence.into_iter().enumerate() {
                let snapshot = store.snapshot();
                let before = snapshot.repos[0].ops_rev;
                let status_rev = match area {
                    DiffArea::Unstaged => snapshot.repos[0].worktree_status_rev,
                    DiffArea::Staged => snapshot.repos[0].staged_status_rev,
                };
                let expected = sequence
                    .get(ix + 1)
                    .map(|path| DiffTarget::working_tree((*path).into(), area));
                cx.update(|window, app| {
                    assert!(
                        view.read(app)
                            .details_pane
                            .read(app)
                            .status_section_focus_handle(section)
                            .is_focused(window)
                    );
                });
                cx.simulate_keystrokes("space");
                wait_for(
                    cx,
                    &view,
                    &store,
                    "Space action and status refresh",
                    |repo| {
                        repo.ops_rev >= before + 2
                            && repo.local_actions_in_flight == 0
                            // Ready lists remain visible during a refresh.
                            && match area {
                                DiffArea::Unstaged => repo.worktree_status_rev > status_rev,
                                DiffArea::Staged => repo.staged_status_rev > status_rev,
                            }
                            && matches!(repo.worktree_status, Loadable::Ready(_))
                            && matches!(repo.staged_status, Loadable::Ready(_))
                    },
                );
                let snapshot = store.snapshot();
                let repo = &snapshot.repos[0];
                assert!(
                    repo.feedback.last_error.is_none(),
                    "{:?}",
                    repo.feedback.last_error
                );
                assert!(
                    !repo
                        .status_entries_for_area(area)
                        .unwrap()
                        .iter()
                        .any(|entry| entry.path == Path::new(path))
                );
                assert_eq!(
                    repo.diff_state.diff_target, expected,
                    "{section:?} {layout:?} {sort:?}, after Space on {path}"
                );
                cx.update(|window, app| {
                    let pane = view.read(app).details_pane.read(app);
                    assert!(pane.status_section_focus_handle(section).is_focused(window));
                    assert!(
                        !pane.status_multi_selection.contains_key(&REPO),
                        "the consumed selection must allow the next diff's row to be highlighted"
                    );
                    assert_eq!(pane.active_repo().unwrap().diff_state.diff_target, expected);
                });
            }
            store.dispatch(Msg::CloseRepo { repo_id: REPO });
            crate::view::test_support::drain_store_worker(&view, cx);
            drop(view);
            scenario.finish().expect("staging scenario teardown");
        }
    }
}

#[gpui::test]
fn staging_a_row_preserves_an_unrelated_multi_selection(cx: &mut gpui::TestAppContext) {
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        exercise(
            cx,
            area,
            Surface::RowUnrelatedSelection,
            Viewed::Diff(area),
            "a.txt",
            true,
        );
    }
}

#[gpui::test]
fn discarding_files_closes_only_the_affected_unstaged_diff(cx: &mut gpui::TestAppContext) {
    for surface in [Surface::DiscardSelected, Surface::DiscardPath] {
        for (viewed, path, closes) in [
            (Viewed::Diff(DiffArea::Unstaged), "a.txt", true),
            (Viewed::Diff(DiffArea::Unstaged), "b.txt", false),
            (Viewed::Diff(DiffArea::Staged), "a.txt", false),
        ] {
            exercise(cx, DiffArea::Unstaged, surface, viewed, path, closes);
        }
    }
}

/// `main` and `theirs` both edit `a.txt`, merged with `--no-commit` into a
/// conflict; `b.txt` is unchanged.
fn conflicted_merge(dir: &Path) {
    // Git for Windows defaults to autocrlf=true, so the backend's checkout would write CRLF.
    conflicted_merge_with_autocrlf(dir, false);
}

fn conflicted_merge_with_autocrlf(dir: &Path, autocrlf: bool) {
    conflicted_merge_files(dir, autocrlf, &["a.txt"]);
}

pub(super) fn conflicted_merge_files(dir: &Path, autocrlf: bool, files: &[&str]) {
    conflicted_merge_texts(dir, autocrlf, files, ["base\n", "ours\n", "theirs\n"]);
}

/// Merge `theirs` into `ours`, both made from `base`, in each of `files`.
fn conflicted_merge_texts(
    dir: &Path,
    autocrlf: bool,
    files: &[&str],
    [base, ours, theirs]: [&str; 3],
) {
    git(dir, &["init", "-q", "-b", "main"]);
    let autocrlf = if autocrlf { "true" } else { "false" };
    git(dir, &["config", "core.autocrlf", autocrlf]);
    for path in ["a.txt", "b.txt"].iter().chain(files) {
        std::fs::write(dir.join(path), base).unwrap();
    }
    git(dir, &["add", "."]);
    commit(dir, "base");
    git(dir, &["checkout", "-qb", "theirs"]);
    for file in files {
        std::fs::write(dir.join(file), theirs).unwrap();
    }
    commit(dir, "theirs");
    git(dir, &["checkout", "-q", "main"]);
    for file in files {
        std::fs::write(dir.join(file), ours).unwrap();
    }
    commit(dir, "ours");
    merge_with_conflicts(dir);
}

/// Merge `theirs` into the branch that is checked out.
fn merge_with_conflicts(dir: &Path) {
    let merge = gitcomet_core::test_support::git_fixture::git_command()
        .arg("-C")
        .arg(dir)
        // Merge checks the committer identity even with --no-commit.
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "merge",
            "--no-commit",
            "theirs",
        ])
        .output()
        .unwrap();
    // Exit code 1 is the expected conflict; anything else is a broken fixture.
    assert_eq!(
        merge.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&merge.stderr)
    );
}

#[gpui::test]
fn checking_out_a_conflict_side_preserves_an_unrelated_diff(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    conflicted_merge(dir.path());
    std::fs::write(dir.path().join("b.txt"), "base\nchanged\n").unwrap();
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(
        status
            .unstaged
            .iter()
            .any(|entry| entry.path == Path::new("a.txt") && entry.conflict.is_some())
    );
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    let target = DiffTarget::working_tree("b.txt".into(), DiffArea::Unstaged);
    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: target.clone(),
    });
    wait_for(cx, &view, &store, "unrelated diff", |repo| {
        repo.diff_state.diff_target.as_ref() == Some(&target) && content_loaded(repo)
    });
    let before = store.snapshot().repos[0].ops_rev;
    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(
                ContextMenuAction::CheckoutConflictSideSelectionOrPath {
                    repo_id: REPO,
                    area: DiffArea::Unstaged,
                    path: "a.txt".into(),
                    side: gitcomet_core::services::ConflictSide::Ours,
                },
                window,
                cx,
            );
        });
    });
    wait_for(cx, &view, &store, "checkout conflict side", |repo| {
        repo.ops_rev >= before + 2 && repo.local_actions_in_flight == 0
    });
    let snapshot = store.snapshot();
    assert!(
        snapshot.repos[0].feedback.last_error.is_none(),
        "{:?}",
        snapshot.repos[0].feedback.last_error
    );
    assert_eq!(
        snapshot.repos[0].diff_state.diff_target.as_ref(),
        Some(&target)
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "ours\n"
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// `conflicted_merge` open in the text resolver on `a.txt`, through the
/// real backend.
fn open_text_resolver(
    cx: &mut gpui::TestAppContext,
) -> (
    tempfile::TempDir,
    AppStore,
    View,
    Entity<DiffRenderer>,
    &mut gpui::VisualTestContext,
) {
    open_resolver_on(cx, conflicted_merge)
}

/// [`open_text_resolver`] on the conflict `fixture` leaves in `a.txt`.
fn open_resolver_on(
    cx: &mut gpui::TestAppContext,
    fixture: impl FnOnce(&Path),
) -> (
    tempfile::TempDir,
    AppStore,
    View,
    Entity<DiffRenderer>,
    &mut gpui::VisualTestContext,
) {
    let dir = crate::test_support::canonical_tempdir();
    fixture(dir.path());
    let (store, view, cx) = open_status_window(cx, dir.path());
    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged),
    });
    wait_for(cx, &view, &store, "the conflict file", |repo| {
        let conflict = &repo.conflict_state;
        let Loadable::Ready(Some(file)) = &conflict.conflict_file else {
            return false;
        };
        // Without markers in it, the pane waits for the sides.
        conflict.conflict_file_load_mode == gitcomet_state::model::ConflictFileLoadMode::Full
            || file
                .current
                .as_ref()
                .is_some_and(|text| text.contains("<<<<<<<"))
    });
    let diff_renderer = cx.update(|_, app| view.read(app).diff_renderer.clone());
    super::shortcuts::wait_until(cx, "the conflict resolver", |cx| {
        draw_and_drain_test_window(cx);
        cx.update(|_, app| {
            diff_renderer.read(app).conflict_resolver.path.as_deref() == Some(Path::new("a.txt"))
        })
    });

    (dir, store, view, diff_renderer, cx)
}

// The first paint can start a second read for the full sides. Tests that
// edit a snapshot need the completed read, including its conflict session.
fn wait_for_full_conflict(
    cx: &mut gpui::VisualTestContext,
    view: &View,
    store: &AppStore,
) -> Arc<AppState> {
    wait_for(cx, view, store, "the full conflict payload", |repo| {
        let conflict = &repo.conflict_state;
        conflict.conflict_file_load_mode == gitcomet_state::model::ConflictFileLoadMode::Full
            && matches!(conflict.conflict_file, Loadable::Ready(Some(_)))
            && conflict.conflict_session.is_some()
    })
}

/// Use Local for the first conflict.
fn pick_ours(pane: &DiffRenderer, cx: &mut gpui::App) {
    pick_conflict(pane, 0, MergeAction::TakeOnly(MergeSide::Local), cx);
}

/// The text resolver saves from the bottom bar's right end, Save & stage
/// rightmost, and keeps both whole in a narrow pane. Save & stage stays off
/// while a conflict is open; once it is picked, it writes and stages the file.
#[gpui::test]
fn the_resolver_saves_and_stages_from_the_bottom_bar(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, diff_renderer, cx) = open_text_resolver(cx);

    let bar = cx.debug_bounds("diff_bottom_bar").expect("the bottom bar");
    let save = cx.debug_bounds("conflict_save").expect("Save");
    let save_stage = cx
        .debug_bounds("conflict_save_stage_frame")
        .expect("a framed Save & stage");
    assert!(
        bar.contains(&save.center()) && bar.contains(&save_stage.center()),
        "the saves sit in the bottom bar: {save:?} {save_stage:?} {bar:?}"
    );
    assert!(
        save.right() <= save_stage.left(),
        "Save & stage is rightmost"
    );
    assert!(
        bar.right() - save_stage.right() <= px(12.0),
        "Save & stage ends at the bar's right edge: {save_stage:?} {bar:?}"
    );

    // A narrow pane takes room from the bar's left side before Save. The
    // fixture's error toasts would cover the bar there.
    cx.update(|_, app| crate::view::test_support::dismiss_error_toasts(&view, app));
    cx.simulate_resize(gpui::size(px(760.0), px(800.0)));
    for _ in 0..3 {
        draw_and_drain_test_window(cx);
    }
    let bar = cx.debug_bounds("diff_bottom_bar").expect("the bottom bar");
    let slot = cx
        .debug_bounds("diff_bar_actions")
        .expect("the action slot");
    let save = cx.debug_bounds("conflict_save").expect("Save");
    let save_stage = cx
        .debug_bounds("conflict_save_stage_frame")
        .expect("Save & stage");
    assert!(
        slot.left() <= save.left() && save_stage.right() <= slot.right(),
        "both saves fit their slot: {save:?} {save_stage:?} {slot:?}"
    );
    assert!(slot.right() <= bar.right(), "{slot:?} {bar:?}");
    let position = cx
        .debug_bounds("diff_bar_position")
        .expect("the file's place");
    assert!(
        position.right() <= slot.left(),
        "the file's place shortens instead of running under the saves: {position:?} {slot:?}"
    );

    for (button, tooltip) in [
        (
            "conflict_save",
            "Save the file with conflict markers around the conflicts that are left",
        ),
        (
            "conflict_save_stage",
            "Resolve the remaining conflict first.",
        ),
    ] {
        assert_eq!(
            crate::kit::test_support::hover_tooltip(cx, button).as_deref(),
            Some(tooltip)
        );
    }
    let conflicted = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    let ops_before = store.snapshot().repos[0].ops_rev;
    click(cx, "conflict_save_stage");
    crate::view::test_support::drain_store_worker(&view, cx);
    let repo = &store.snapshot().repos[0];
    assert_eq!(
        repo.ops_rev, ops_before,
        "a disabled save does not dispatch an action"
    );
    assert_eq!(
        repo.local_actions_in_flight, 0,
        "nothing is staged while a conflict is open"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        conflicted
    );

    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
        });
    });
    draw_and_drain_test_window(cx);
    click(cx, "conflict_save_stage");
    wait_for(cx, &view, &store, "save and stage the resolution", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });

    let snapshot = store.snapshot();
    assert!(
        snapshot.repos[0].feedback.last_error.is_none(),
        "{:?}",
        snapshot.repos[0].feedback.last_error
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "ours\n"
    );
    assert_eq!(
        git_output(dir.path(), &["ls-files", "--unmerged"]),
        b"",
        "the resolution is staged"
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn focused_mergetool_refuses_to_delete_an_external_edit(cx: &mut gpui::TestAppContext) {
    use std::sync::atomic::AtomicI32;
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let exit = Arc::new(AtomicI32::new(-1));
    let file = dir.path().join("a.txt");
    std::fs::write(&file, b"external edit\n").unwrap();
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.merge_files = Some(merge_window("a.txt", &exit, cx));
            pane.focused_mergetool_delete_and_exit(REPO, Path::new("a.txt"), cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(std::fs::read(&file).unwrap(), b"external edit\n");
    assert_eq!(closing_code(cx, &renderer), Some(2));
    assert_eq!(
        cx.update(|_, app| renderer.read(app).focused_retry_available()),
        Some(false)
    );
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let errors = view.read(app).toast_host.read(app).error_notices();
        let notice = errors
            .iter()
            .map(|(_, notice)| &notice.text)
            .find(|text| text.summary.contains("changed on disk"))
            .expect("the visible notice explains the stale target");
        assert!(notice.summary.contains("preserved"));
        assert!(!notice.summary.contains("a.txt"));
        assert!(
            notice
                .details
                .as_deref()
                .is_some_and(|s| s.contains("a.txt"))
        );
    });
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| pane.clear_diff_selection_or_exit(REPO, cx));
    });
    assert_eq!(closing_code(cx, &renderer), Some(1), "explicit abort");
    assert_eq!(std::fs::read(&file).unwrap(), b"external edit\n");
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// Git puts the conflicted file back when it stops waiting for a merge. Its
/// text is the same, so there is nothing to protect from the save.
#[gpui::test]
fn focused_mergetool_saves_over_the_file_that_git_put_back(cx: &mut gpui::TestAppContext) {
    use std::sync::atomic::{AtomicI32, Ordering};
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let exit = Arc::new(AtomicI32::new(-1));
    let file = dir.path().join("a.txt");
    let backup = dir.path().join("a_BACKUP_1.txt");
    std::fs::copy(&file, &backup).unwrap();
    std::fs::rename(&backup, &file).unwrap();
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.merge_files = Some(merge_window("a.txt", &exit, cx));
            pick_ours(pane, cx);
            pane.focused_mergetool_save_and_exit(REPO, "a.txt".into(), cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(std::fs::read(&file).unwrap(), b"ours\n");
    assert_eq!(exit.load(Ordering::SeqCst), 0);
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn focused_mergetool_keeps_new_edits_during_a_save(cx: &mut gpui::TestAppContext) {
    use std::sync::atomic::{AtomicI32, Ordering};
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let exit = Arc::new(AtomicI32::new(-1));
    let file = dir.path().join("a.txt");
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = GitCometViewMode::FocusedMergetool;
            pane.merge_files = Some(merge_window("a.txt", &exit, cx));
            pick_ours(pane, cx);
            pane.focused_mergetool_save_and_exit(REPO, "a.txt".into(), cx);
            assert!(pane.conflict_save_pending());
            type_at_end(pane, "later\n", cx);
            pane.focused_mergetool_delete_and_exit(REPO, Path::new("a.txt"), cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(std::fs::read(&file).unwrap(), b"ours\n");
    // Git keeps what is saved if the window closes now.
    assert_eq!(closing_code(cx, &renderer), Some(0));
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert_eq!(result_text(pane, cx), "ours\nlater\n");
            pane.retry_focused_save(cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(exit.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"ours\nlater\n");
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// With `core.autocrlf=true` the stages hold LF and Git writes the working
/// file with CRLF. A resolution built from the stages is saved with CRLF
/// too, by Save and by the focused window's Save & close; saved as LF,
/// `git add` refuses it under `core.safecrlf=true`.
fn save_under_autocrlf(cx: &mut gpui::TestAppContext, close: bool) {
    let (dir, store, view, diff_renderer, cx) =
        open_resolver_on(cx, |dir| conflicted_merge_with_autocrlf(dir, true));
    let file = dir.path().join("a.txt");
    assert!(std::fs::read(&file).unwrap().ends_with(b"theirs\r\n"));
    wait_for_full_conflict(cx, &view, &store);
    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
        });
    });
    draw_and_drain_test_window(cx);
    if close {
        cx.update(|_, app| {
            diff_renderer.update(app, |pane, cx| {
                pane.focused_mergetool_save_and_exit(REPO, "a.txt".into(), cx);
            });
        });
        wait_for_conflict_save(cx, &view);
    } else {
        let ops_before = store.snapshot().repos[0].ops_rev;
        click(cx, "conflict_save");
        wait_for(cx, &view, &store, "save the resolution", |repo| {
            repo.ops_rev >= ops_before + 2 && repo.local_actions_in_flight == 0
        });
        let error = store.snapshot().repos[0].feedback.last_error.clone();
        assert!(error.is_none(), "{error:?}");
    }

    assert_eq!(std::fs::read(&file).unwrap(), b"ours\r\n");
    git(dir.path(), &["-c", "core.safecrlf=true", "add", "a.txt"]);
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn the_resolver_saves_the_line_endings_git_checks_out(cx: &mut gpui::TestAppContext) {
    save_under_autocrlf(cx, false);
}

#[gpui::test]
fn save_and_close_writes_the_line_endings_git_checks_out(cx: &mut gpui::TestAppContext) {
    save_under_autocrlf(cx, true);
}

/// The bar's plain Save writes the resolution and leaves the file unmerged.
#[gpui::test]
fn the_resolver_bar_save_writes_without_staging(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, diff_renderer, cx) = open_text_resolver(cx);
    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
        });
    });
    draw_and_drain_test_window(cx);
    let ops_before = store.snapshot().repos[0].ops_rev;
    click(cx, "conflict_save");
    wait_for(cx, &view, &store, "save the resolution", |repo| {
        repo.ops_rev >= ops_before + 2 && repo.local_actions_in_flight == 0
    });

    let snapshot = store.snapshot();
    assert!(
        snapshot.repos[0].feedback.last_error.is_none(),
        "{:?}",
        snapshot.repos[0].feedback.last_error
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "ours\n"
    );
    assert!(
        !git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty(),
        "Save leaves the file unmerged"
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// Ctrl+S keeps what was done so far. It stages the file only once no conflict
/// is left in it.
#[gpui::test]
fn the_save_shortcut_stages_only_a_finished_merge(cx: &mut gpui::TestAppContext) {
    let texts = [
        "1\nmiddle\n2\n",
        "ours 1\nmiddle\nours 2\n",
        "theirs 1\nmiddle\ntheirs 2\n",
    ];
    let (dir, store, view, diff_renderer, cx) = open_resolver_on(cx, |dir| {
        conflicted_merge_texts(dir, false, &["a.txt"], texts)
    });
    // Git joins two conflicts with so little between them. They are apart once
    // the sides are loaded.
    wait_for_full_conflict(cx, &view, &store);
    wait_for_merge(cx, &view, 2);
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_app_keys_for_test(app);
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        let input = result_input(diff_renderer.read(app), app);
        input.read(app).focus_handle().focus(window, app);
    });

    cx.update(|_, app| diff_renderer.update(app, |pane, cx| pick_ours(pane, cx)));
    draw_and_drain_test_window(cx);
    cx.simulate_keystrokes("ctrl-s");
    let kept = "ours 1\nmiddle\n<<<<<<< HEAD\nours 2\n=======\ntheirs 2\n>>>>>>> theirs\n";
    let on_disk = || std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    wait_for(
        cx,
        &view,
        &store,
        "save the conflict that is left",
        |repo| repo.local_actions_in_flight == 0 && on_disk() == kept,
    );
    assert!(
        !git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty(),
        "the file still has a conflict"
    );

    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_conflict(pane, 1, MergeAction::TakeOnly(MergeSide::Local), cx);
        });
    });
    draw_and_drain_test_window(cx);
    cx.simulate_keystrokes("ctrl-s");
    wait_for(cx, &view, &store, "save and stage the merge", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });
    assert_eq!(on_disk(), texts[1]);
    assert!(git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty());
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// No line of the file can be taken for one of the markers around a conflict.
#[gpui::test]
fn a_conflict_is_saved_with_markers_that_no_line_looks_like(cx: &mut gpui::TestAppContext) {
    let texts = ["base", "ours", "theirs"].map(|name| format!("Title\n=======\n{name}\n"));
    let (dir, store, view, _, cx) = open_resolver_on(cx, |dir| {
        let texts = [&texts[0][..], &texts[1], &texts[2]];
        conflicted_merge_texts(dir, false, &["a.txt"], texts)
    });
    let read = wait_for_full_conflict(cx, &view, &store);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    let last_read = |state: &AppState| state.repos[0].conflict_state.load_request();
    let is_read_again = last_read(&store.snapshot()) != last_read(&read);
    assert!(!is_read_again, "its sides are the same as before");
    let marked = "<<<<<<<< HEAD\nours\n========\ntheirs\n>>>>>>>> theirs\n";
    let on_disk = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(on_disk, format!("Title\n=======\n{marked}"));
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// A conflict in `a.txt` around which Git writes the markers that the file's
/// attributes ask for.
fn conflict_with_short_markers(dir: &Path) {
    conflicted_merge(dir);
    let attribute = "a.txt conflict-marker-size=3\n";
    std::fs::write(dir.join(".gitattributes"), attribute).unwrap();
    git(dir, &["add", ".gitattributes"]);
    git(dir, &["checkout", "-q", "--merge", "--", "a.txt"]);
    let marked = std::fs::read_to_string(dir.join("a.txt")).unwrap();
    assert!(marked.starts_with("<<< "), "{marked}");
}

/// A conflict in `a.txt` that Git marked before the merge brought an attribute
/// that asks for longer markers.
fn conflict_with_markers_from_before(dir: &Path) {
    conflicted_merge(dir);
    git(dir, &["merge", "--abort"]);
    git(dir, &["checkout", "-q", "theirs"]);
    let attribute = "a.txt conflict-marker-size=32\n";
    std::fs::write(dir.join(".gitattributes"), attribute).unwrap();
    git(dir, &["add", ".gitattributes"]);
    commit(dir, "longer markers");
    git(dir, &["checkout", "-q", "main"]);
    merge_with_conflicts(dir);
    let marked = std::fs::read_to_string(dir.join("a.txt")).unwrap();
    assert!(marked.starts_with("<<<<<<< "), "{marked}");
}

#[gpui::test]
fn a_conflict_with_short_markers_has_to_be_decided(cx: &mut gpui::TestAppContext) {
    decide_a_marked_conflict(cx, conflict_with_short_markers, 3);
}

#[gpui::test]
fn a_conflict_marked_before_the_attributes_changed_has_to_be_decided(
    cx: &mut gpui::TestAppContext,
) {
    decide_a_marked_conflict(cx, conflict_with_markers_from_before, 32);
}

/// The conflict that `fixture` leaves in `a.txt` is open until somebody decides
/// it. When it is saved before that, its markers have `size` characters.
fn decide_a_marked_conflict(cx: &mut gpui::TestAppContext, fixture: fn(&Path), size: usize) {
    let (dir, store, view, diff_renderer, cx) = open_resolver_on(cx, fixture);
    wait_for_full_conflict(cx, &view, &store);
    draw_and_drain_test_window(cx);
    let tooltip = crate::kit::test_support::hover_tooltip(cx, "conflict_save_stage");
    assert_eq!(
        tooltip.as_deref(),
        Some("Resolve the remaining conflict first.")
    );
    let on_disk = || std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    // What Git calls the sides here depends on its version.
    let written_by_git = on_disk();
    let of_size = |line: &str| match line.chars().next() {
        Some(marker @ ('<' | '|' | '=' | '>')) => {
            let name = line.trim_start_matches(marker);
            format!("{}{name}", marker.to_string().repeat(size))
        }
        _ => line.to_string(),
    };
    let expected: Vec<_> = written_by_git.lines().map(of_size).collect();
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    crate::view::test_support::drain_store_worker(&view, cx);
    assert_eq!(on_disk().lines().collect::<Vec<_>>(), expected);

    cx.update(|_, app| diff_renderer.update(app, |pane, cx| pick_ours(pane, cx)));
    draw_and_drain_test_window(cx);
    click(cx, "conflict_save_stage");
    wait_for(cx, &view, &store, "save and stage the resolution", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });
    assert_eq!(on_disk(), "ours\n");
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// The button goes by what was followed from edit to edit. The text that is
/// staged is searched for markers all the same.
#[gpui::test]
fn markers_typed_into_the_result_are_not_staged(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, diff_renderer, cx) = open_text_resolver(cx);
    wait_for_full_conflict(cx, &view, &store);
    let on_disk = || std::fs::read(dir.path().join("a.txt")).unwrap();
    let before = on_disk();
    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
            type_at_end(pane, "<<<<<<< a\nb\n=======\nc\n>>>>>>> d\n", cx);
        });
    });
    draw_and_drain_test_window(cx);
    let reason = "Remove the conflict markers from the result first.";
    let tooltip = crate::kit::test_support::hover_tooltip(cx, "conflict_save_stage");
    assert_eq!(tooltip.as_deref(), Some(reason));

    cx.update(|_, app| {
        let merge = diff_renderer.read(app).merge_view().cloned().unwrap();
        merge.update(app, |merge, _| merge.forget_marker_lines());
        diff_renderer.update(app, |_, cx| cx.notify());
    });
    draw_and_drain_test_window(cx);
    click(cx, "conflict_save_stage");
    crate::view::test_support::drain_store_worker(&view, cx);
    let messages = cx.update(|_, app| {
        let toasts = view.read(app).toast_host.read(app);
        toasts.toasts_for_tests(app)
    });
    assert!(messages.iter().any(|(_, text)| text == reason));
    assert_eq!(on_disk(), before);
    assert!(!git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty());
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// Ctrl+S saves the merge, also while two versions of it are compared.
#[gpui::test]
fn the_save_shortcut_works_while_versions_are_compared(cx: &mut gpui::TestAppContext) {
    use crate::view::panes::diff::ComparedVersions;
    let (dir, store, view, diff_renderer, cx) = open_text_resolver(cx);
    wait_for_full_conflict(cx, &view, &store);
    let versions = ComparedVersions::ALL[0];
    cx.update(|_, app| {
        crate::app::bind_app_keys_for_test(app);
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
            pane.compare_versions(versions, cx);
        });
    });
    draw_and_drain_test_window(cx);
    let compared = cx.update(|_, app| diff_renderer.read(app).compared_versions());
    assert_eq!(compared, Some(versions));
    cx.simulate_keystrokes("ctrl-s");
    wait_for(cx, &view, &store, "save and stage the merge", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });
    let on_disk = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(on_disk, "ours\n");
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

fn save_cached_resolver_during_reload(
    cx: &mut gpui::TestAppContext,
    external_contents: Option<&str>,
) {
    let (dir, store, view, diff_renderer, cx) = open_text_resolver(cx);
    wait_for_full_conflict(cx, &view, &store);
    cx.update(|_, app| {
        diff_renderer.update(app, |pane, cx| {
            pick_ours(pane, cx);
        });
    });
    let mut loading_state = store.snapshot().as_ref().clone();
    let conflict = &mut loading_state.repos[0].conflict_state;
    conflict.conflict_file = Loadable::Loading;
    conflict.conflict_session = None;
    conflict.conflict_rev = conflict.conflict_rev.wrapping_add(1);
    super::shortcuts::apply_state(cx, &view, Arc::new(loading_state));
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        assert_eq!(result_text(diff_renderer.read(app), app), "ours\n");
    });
    let unmerged_before = git_output(dir.path(), &["ls-files", "--unmerged"]);
    assert!(!unmerged_before.is_empty());
    if let Some(contents) = external_contents {
        std::fs::write(dir.path().join("a.txt"), contents).unwrap();
    }
    let ops_before = store.snapshot().repos[0].ops_rev;
    click(cx, "conflict_save");
    wait_for(cx, &view, &store, "complete cached resolver save", |repo| {
        repo.ops_rev >= ops_before + 2 && repo.local_actions_in_flight == 0
    });
    let snapshot = store.snapshot();
    let error = &snapshot.repos[0].feedback.last_error;
    match external_contents {
        None => assert!(error.is_none(), "{error:?}"),
        Some(_) => assert!(
            error
                .as_ref()
                .is_some_and(|error| error.contains("The file changed on disk")),
            "{error:?}"
        ),
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        external_contents.unwrap_or("ours\n")
    );
    assert_eq!(
        git_output(dir.path(), &["ls-files", "--unmerged"]),
        unmerged_before
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn the_resolver_bar_saves_cached_output_during_reload(cx: &mut gpui::TestAppContext) {
    save_cached_resolver_during_reload(cx, None);
}

#[gpui::test]
fn the_resolver_bar_preserves_external_changes_during_reload(cx: &mut gpui::TestAppContext) {
    save_cached_resolver_during_reload(cx, Some("external edit\n"));
}

#[derive(Clone, Copy)]
enum MixedChoiceRefresh {
    Unchanged,
    EditedAfterSave,
    ExternalEdit,
    Unresolved,
}

fn save_mixed_choices_after_refresh(cx: &mut gpui::TestAppContext, refresh: MixedChoiceRefresh) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    wait_for_full_conflict(cx, &view, &store);
    let is_unresolved = matches!(refresh, MixedChoiceRefresh::Unresolved);
    let expected_output = if is_unresolved {
        "ours\n"
    } else {
        "ours\ntheirs\n"
    };
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            // The arrow of one side leaves the other one to decide.
            pick_conflict(pane, 0, MergeAction::Take(MergeSide::Local), cx);
            if !is_unresolved {
                pick_conflict(pane, 0, MergeAction::Take(MergeSide::Remote), cx);
            }
            assert_eq!(result_text(pane, cx), expected_output);
            let open = pane.conflict_save_check(cx).unresolved_blocks;
            assert_eq!(open, usize::from(is_unresolved));
        });
    });
    cx.update(|_, app| {
        assert!(renderer.read(app).conflict_resolved_output_is_modified());
    });
    let original = std::fs::read(dir.path().join("a.txt")).unwrap();
    let external = b"external edit\n";
    let mut reloaded = store.snapshot().as_ref().clone();
    let conflict = &mut reloaded.repos[0].conflict_state;
    let Loadable::Ready(Some(file)) = &mut conflict.conflict_file else {
        panic!("loaded fixture");
    };
    if matches!(refresh, MixedChoiceRefresh::ExternalEdit) {
        std::fs::write(dir.path().join("a.txt"), external).unwrap();
        file.current = Some("external edit\n".into());
        file.current_bytes = Some(Arc::from(external.as_slice()));
    }
    conflict.conflict_rev += 1;
    super::shortcuts::apply_state(cx, &view, Arc::new(reloaded));
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(result_text(pane, app), expected_output);
        assert!(pane.conflict_resolved_output_is_modified());
        let open = pane.conflict_save_check(app).unresolved_blocks;
        assert_eq!(open, usize::from(is_unresolved));
    });
    let unmerged = git_output(dir.path(), &["ls-files", "--unmerged"]);
    assert!(!unmerged.is_empty());
    let ops_before = store.snapshot().repos[0].ops_rev;
    let conflict_rev_before = store.snapshot().repos[0].conflict_state.conflict_rev;
    if is_unresolved {
        click(cx, "conflict_save_stage");
        crate::view::test_support::drain_store_worker(&view, cx);
        assert_eq!(store.snapshot().repos[0].ops_rev, ops_before);
        assert_eq!(store.snapshot().repos[0].local_actions_in_flight, 0);
        assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), original);
    }
    click(cx, "conflict_save");
    wait_for(
        cx,
        &view,
        &store,
        "the mixed choice save completion",
        |repo| repo.ops_rev >= ops_before + 2 && repo.local_actions_in_flight == 0,
    );
    if is_unresolved {
        assert_eq!(
            std::fs::read(dir.path().join("a.txt")).unwrap(),
            original,
            "the side that is left stays in the markers"
        );
    } else {
        let snapshot = store.snapshot();
        if matches!(refresh, MixedChoiceRefresh::ExternalEdit) {
            assert!(
                snapshot.repos[0]
                    .feedback
                    .last_error
                    .as_ref()
                    .is_some_and(|error| error.contains("The file changed on disk"))
            );
            assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), external);
            store.dispatch(Msg::LoadConflictFile {
                repo_id: REPO,
                path: PathBuf::from("a.txt"),
                mode: gitcomet_state::model::ConflictFileLoadMode::Full,
            });
            wait_for(
                cx,
                &view,
                &store,
                "the external bytes after the refused save",
                |repo| {
                    repo.conflict_state.conflict_rev > conflict_rev_before
                        && matches!(
                            &repo.conflict_state.conflict_file,
                            Loadable::Ready(Some(file))
                                if file.path.as_path() == Path::new("a.txt")
                                    && file.current.as_deref() == Some("external edit\n")
                        )
                },
            );
            cx.update(|_, app| {
                assert_eq!(result_text(renderer.read(app), app), expected_output);
            });
            let second_ops_before = store.snapshot().repos[0].ops_rev;
            click(cx, "conflict_save");
            wait_for(cx, &view, &store, "refuse the stale save again", |repo| {
                repo.ops_rev >= second_ops_before + 2 && repo.local_actions_in_flight == 0
            });
            assert!(
                store.snapshot().repos[0]
                    .feedback
                    .last_error
                    .as_ref()
                    .is_some_and(|error| error.contains("The file changed on disk"))
            );
            assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), external);
        } else {
            assert_eq!(snapshot.repos[0].feedback.last_error, None);
            assert_eq!(
                std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
                expected_output
            );
        }
    }
    if matches!(refresh, MixedChoiceRefresh::EditedAfterSave) {
        store.dispatch(Msg::LoadConflictFile {
            repo_id: REPO,
            path: PathBuf::from("a.txt"),
            mode: gitcomet_state::model::ConflictFileLoadMode::Full,
        });
        wait_for(
            cx,
            &view,
            &store,
            "the completed mixed save's reloaded bytes",
            |repo| {
                repo.ops_rev >= ops_before + 2
                    && repo.local_actions_in_flight == 0
                    && repo.conflict_state.conflict_rev > conflict_rev_before
                    && matches!(
                        &repo.conflict_state.conflict_file,
                        Loadable::Ready(Some(file))
                            if file.path.as_path() == Path::new("a.txt")
                                && file.current.as_deref() == Some(expected_output)
                    )
            },
        );
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                assert_eq!(result_text(pane, cx), expected_output);
                result_input(pane, cx).update(cx, |input, cx| {
                    input.replace_utf8_range(0..0, "second edit\n", cx);
                });
            });
        });
        cx.run_until_parked();
        let edited_output = format!("second edit\n{expected_output}");
        cx.update(|_, app| {
            let pane = renderer.read(app);
            assert!(pane.conflict_resolved_output_is_modified());
            assert_eq!(result_text(pane, app), edited_output);
        });
        let second_ops_before = store.snapshot().repos[0].ops_rev;
        click(cx, "conflict_save");
        wait_for(cx, &view, &store, "save the next local edit", |repo| {
            repo.ops_rev >= second_ops_before + 2 && repo.local_actions_in_flight == 0
        });
        assert_eq!(store.snapshot().repos[0].feedback.last_error, None);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            edited_output
        );
    }
    assert_eq!(
        git_output(dir.path(), &["ls-files", "--unmerged"]),
        unmerged
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

#[gpui::test]
fn the_resolver_bar_saves_mixed_choices_after_an_unchanged_refresh(cx: &mut gpui::TestAppContext) {
    save_mixed_choices_after_refresh(cx, MixedChoiceRefresh::Unchanged);
}

#[gpui::test]
fn the_resolver_bar_saves_another_edit_after_mixed_save_reload(cx: &mut gpui::TestAppContext) {
    save_mixed_choices_after_refresh(cx, MixedChoiceRefresh::EditedAfterSave);
}

#[gpui::test]
fn the_resolver_bar_preserves_external_bytes_under_retained_mixed_choices(
    cx: &mut gpui::TestAppContext,
) {
    save_mixed_choices_after_refresh(cx, MixedChoiceRefresh::ExternalEdit);
}

#[gpui::test]
fn the_resolver_bar_keeps_the_side_that_is_left_in_markers(cx: &mut gpui::TestAppContext) {
    save_mixed_choices_after_refresh(cx, MixedChoiceRefresh::Unresolved);
}

#[derive(Clone, Copy, Debug)]
enum EditorKeyFocus {
    Panel,
    Search,
}

/// While the editor is open, Save owns Ctrl/Cmd+S and Stage is off the bar,
/// so no key may stage the on-disk file underneath unsaved edits.
#[gpui::test]
fn editing_keys_save_the_buffer_and_never_stage(cx: &mut gpui::TestAppContext) {
    for focus in [EditorKeyFocus::Panel, EditorKeyFocus::Search] {
        press_editor_keys(cx, focus);
    }
}

fn press_editor_keys(cx: &mut gpui::TestAppContext, focus: EditorKeyFocus) {
    let dir = tempfile::tempdir().unwrap();
    let mut scenario = ScenarioApp {
        app: cx.new_app(),
        store: None,
        finished: false,
    };
    let cx = &mut scenario.app;
    restore_repository(dir.path(), clean_repository_template());
    std::fs::write(dir.path().join("a.txt"), "base\n").unwrap();
    git(dir.path(), &["add", "a.txt"]);
    std::fs::write(dir.path().join("a.txt"), "base\nunstaged\n").unwrap();
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    scenario.store = Some(store.clone());
    store.disable_repo_monitors_for_test();
    let store_for_view = store.clone();
    let (view, cx) = cx
        .add_window_view(|window, cx| GitCometView::new(store_for_view, events, None, window, cx));
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    cx.update(|_, app| {
        view.read(app).diff_renderer.clone().update(app, |pane, _| {
            pane.auto_save_file_edits = false;
        });
    });
    store.dispatch(Msg::OpenFileEditor {
        repo_id: REPO,
        path: "a.txt".into(),
    });
    wait_for(cx, &view, &store, "editor open", |repo| {
        repo.diff_state.edit_mode
    });
    wait_for_displayed_content(cx, &view);
    type_unsaved_line(cx, &view, "base\nunstaged\n");
    let diff_renderer = cx.update(|_, app| view.read(app).diff_renderer.clone());
    cx.update(|window, app| {
        app.clear_key_bindings();
        crate::app::bind_app_keys_for_test(app);
        crate::app::install_global_diff_shortcut_fallback_for_test(app);
        diff_renderer.update(app, |pane, cx| match focus {
            EditorKeyFocus::Panel => pane.diff_panel_focus_handle.clone().focus(window, cx),
            EditorKeyFocus::Search => {
                assert!(pane.open_search_for_active_view(window, cx));
            }
        });
    });
    draw_and_drain_test_window(cx);
    let index_before = git_output(dir.path(), &["ls-files", "--stage"]);
    let ops_before = store.snapshot().repos[0].ops_rev;

    if matches!(focus, EditorKeyFocus::Panel) {
        cx.simulate_keystrokes("space");
        draw_and_drain_test_window(cx);
        crate::view::test_support::drain_store_worker(&view, cx);
        assert_eq!(
            store.snapshot().repos[0].ops_rev,
            ops_before,
            "{focus:?}: Space must not stage while editing"
        );
        cx.update(|_, app| {
            let pane = diff_renderer.read(app);
            assert!(pane.is_file_editor_active(), "{focus:?}: still editing");
            assert!(pane.file_editor_is_dirty(), "{focus:?}: edits kept");
        });
    }

    cx.simulate_keystrokes("secondary-s");
    draw_and_drain_test_window(cx);
    super::finish_editor_saves(&view, cx);
    wait_for(cx, &view, &store, "save returns from the editor", |repo| {
        !repo.diff_state.edit_mode
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "unsaved\nbase\nunstaged\n",
        "{focus:?}: Ctrl/Cmd+S saves the buffer"
    );
    assert_eq!(
        git_output(dir.path(), &["ls-files", "--stage"]),
        index_before,
        "{focus:?}: Ctrl/Cmd+S must not stage while editing"
    );

    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
    drop(view);
    scenario.finish().expect("editor keys teardown");
}

#[gpui::test]
fn resolve_button_menu_discards_a_conflict_as_ours(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    conflicted_merge(dir.path());
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);

    let row = format!("status_row_{}_unstaged_0", REPO.0);
    let bounds = cx.debug_bounds(Box::leak(row.into_boxed_str())).unwrap();
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    draw_and_drain_test_window(cx);
    click(cx, &format!("status_stage_button_{}_unstaged_0", REPO.0));
    let popover = cx.update(|_, app| {
        view.read(app)
            .popover_host
            .read(app)
            .popover_kind_for_tests()
    });
    assert_eq!(
        popover,
        Some(PopoverKind::StatusConflictMenu {
            repo_id: REPO,
            area: DiffArea::Unstaged,
            path: "a.txt".into(),
        })
    );

    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(
                ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                    repo_id: REPO,
                    area: DiffArea::Unstaged,
                    path: "a.txt".into(),
                },
                window,
                cx,
            );
        });
    });
    draw_and_drain_test_window(cx);
    click(cx, "discard_changes_go");
    wait_for(cx, &view, &store, "discard the conflict", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });

    let snapshot = store.snapshot();
    assert!(
        snapshot.repos[0].feedback.last_error.is_none(),
        "{:?}",
        snapshot.repos[0].feedback.last_error
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "ours\n"
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// Discard in the staged list drops the staged pointer as well as a moved
/// checkout: the pointer and the checkout go back to HEAD's.
#[gpui::test]
fn the_staged_lists_submodule_discard_goes_back_to_head(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (parent, child) = (dir.path().join("parent"), dir.path().join("child"));
    for repo in [&parent, &child] {
        std::fs::create_dir(repo).unwrap();
        restore_repository(repo, clean_repository_template());
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        commit(repo, "base");
    }
    git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            child.to_str().unwrap(),
            "lib",
        ],
    );
    commit(&parent, "add lib");
    let lib = parent.join("lib");
    let head_of = |repo: &Path| {
        String::from_utf8_lossy(&git_output(repo, &["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    };
    let recorded = head_of(&lib);
    for file in ["b.txt", "c.txt"] {
        std::fs::write(lib.join(file), "new\n").unwrap();
        git(&lib, &["add", file]);
        commit(&lib, file);
        if file == "b.txt" {
            git(&parent, &["add", "lib"]);
        }
    }
    let backend = gitcomet_git_gix::GixBackend.open(&parent).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, &parent);
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);

    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(
                ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                    repo_id: REPO,
                    area: DiffArea::Staged,
                    path: "lib".into(),
                },
                window,
                cx,
            );
        });
    });
    draw_and_drain_test_window(cx);
    click(cx, "discard_changes_go");
    wait_for(cx, &view, &store, "discard the submodule", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.staged.is_empty())
    });

    assert_eq!(
        String::from_utf8_lossy(&git_output(&parent, &["rev-parse", ":lib"])).trim(),
        recorded,
        "the staged pointer is gone"
    );
    assert_eq!(head_of(&lib), recorded, "the checkout is back at HEAD's");
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// The staged list offers Discard only for a submodule, so a discard there
/// restores that pointer alone, even inside a larger selection: the plain
/// discard would delete a new staged file from disk.
#[gpui::test]
fn a_staged_submodule_discard_leaves_the_rest_of_the_selection(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    restore_repository(dir.path(), clean_repository_template());
    std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
    git(dir.path(), &["add", "a.txt"]);
    commit(dir.path(), "base");
    std::fs::write(dir.path().join("notes.md"), "new\n").unwrap();
    git(dir.path(), &["add", "notes.md"]);
    let head =
        String::from_utf8_lossy(&git_output(dir.path(), &["rev-parse", "HEAD"])).into_owned();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    git(
        dir.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},lib", head.trim()),
        ],
    );
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store.clone(), events);
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    cx.update(|_, app| {
        view.read(app).details_pane.clone().update(app, |pane, cx| {
            pane.status_multi_selection.insert(
                REPO,
                StatusMultiSelection {
                    staged: vec!["lib".into(), "notes.md".into()],
                    ..Default::default()
                },
            );
            cx.notify();
        });
    });

    cx.update(|window, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.context_menu_activate_action(
                ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                    repo_id: REPO,
                    area: DiffArea::Staged,
                    path: "lib".into(),
                },
                window,
                cx,
            );
        });
    });
    draw_and_drain_test_window(cx);
    click(cx, "discard_changes_go");
    wait_for(cx, &view, &store, "discard the submodule", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.staged.len() < 2)
    });

    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md"))
            .ok()
            .as_deref(),
        Some("new\n"),
        "the new staged file stays on disk"
    );
    assert_eq!(
        String::from_utf8_lossy(&git_output(
            dir.path(),
            &["diff", "--cached", "--name-only"]
        ))
        .trim(),
        "notes.md"
    );
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}

/// With the diff in a window of its own, Stage in the main window's status
/// list keeps that window in front. The button's hop to the diff raised the
/// diff's window, so the next click and the arrow keys went there.
#[gpui::test]
fn the_stage_button_leaves_a_detached_diff_behind(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    restore_repository(dir.path(), clean_repository_template());
    std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
    git(dir.path(), &["add", "a.txt"]);
    commit(dir.path(), "base");
    std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();
    let backend = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let status = backend
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let mut repo = opening_repo_state(REPO, dir.path());
    repo.open = Loadable::Ready(());
    repo.repository_mode = Some(gitcomet_core::domain::RepositoryMode::WorkingTree);
    repo.worktree_status = Loadable::Ready(status.unstaged.clone());
    repo.staged_status = Loadable::Ready(status.staged.clone());
    repo.status = Loadable::Ready(Arc::new(status));
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    store.disable_repo_monitors_for_test();
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store.clone(), events, None, window, cx));
    crate::view::test_support::drain_store_worker(&view, cx);
    super::shortcuts::apply_state(cx, &view, app_state_with_repo(repo, REPO));
    store.insert_repo_for_test(REPO, backend);
    cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
    cx.update(|_, app| {
        view.update(app, |root, cx| {
            root.set_diff_placement(DiffPlacement::ExternalWindow, cx)
        });
    });
    let target = DiffTarget::working_tree("a.txt".into(), DiffArea::Unstaged);
    store.dispatch(Msg::SelectDiff {
        repo_id: REPO,
        target: target.clone(),
    });
    wait_for(cx, &view, &store, "the diff opens", |repo| {
        repo.diff_state.diff_target.as_ref() == Some(&target)
    });
    let main = cx.update(|window, app| {
        assert!(
            view.read(app)
                .main_pane
                .read(app)
                .external_diff_window()
                .is_some(),
            "the diff has a window of its own"
        );
        window.activate();
        window.window_handle()
    });
    draw_and_drain_test_window(cx);
    assert_eq!(cx.cx.update(|app| app.active_window()), Some(main));

    let row = format!("status_row_{}_unstaged_0", REPO.0);
    let bounds = cx.debug_bounds(Box::leak(row.into_boxed_str())).unwrap();
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    draw_and_drain_test_window(cx);
    click(cx, &format!("status_stage_button_{}_unstaged_0", REPO.0));
    assert_eq!(
        cx.cx.update(|app| app.active_window()),
        Some(main),
        "Stage keeps the main window in front"
    );

    wait_for(cx, &view, &store, "the file staged", |repo| {
        repo.local_actions_in_flight == 0
            && matches!(&repo.status, Loadable::Ready(status) if status.unstaged.is_empty())
    });
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(&view, cx);
}
